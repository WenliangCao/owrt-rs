//! OpenWrt's libvalidate rule language (Cargo feature `validation`).
//!
//! A [`Rule`] borrows its description, not the value or a process-global
//! configuration. Compile once for lists or repeated values. For native
//! callers [`Field`] also decodes the option:expression:default contract.
//! Only use trusted programs: a rule can ask for filesystem or UCI lookups
//! and POSIX ERE compilation. Use [`Rule::validate_pure`] to exclude those.
mod cli;
mod field;
mod parser;
mod scalar;

use crate::{Context, OptionValue};
use owrt_platform::procd::compatibility::regex_matches_bytes;
use scalar::Scalar;
use std::ffi::OsStr;
use std::fmt;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::FileTypeExt;

#[doc(hidden)]
pub use cli::command;
pub use field::{Field, Origin, Value};

/// A successful libvalidate classification. None means invalid, not a string.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    Bool,
    Number,
    String,
}

/// Conservative capabilities of the entire program, including skipped arms.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Needs {
    /// May load a package via the caller's context or the OpenWrt default.
    pub configuration: bool,
    /// May inspect a file type or compile a POSIX extended regular expression.
    pub system: bool,
}

/// Parsing fails before any lookup or evaluation, including earlier arms.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Syntax {
    TooLong,
    Unterminated,
    Function,
    End,
    Call,
    Separator,
    Nul,
}

impl fmt::Display for Syntax {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::TooLong => "expression too long",
            Self::Unterminated => "unterminated string",
            Self::Function => "unrecognized function",
            Self::End => "unexpected EOF",
            Self::Call => "expected '(' or EOF after function label",
            Self::Separator => "expected ',' after literal",
            Self::Nul => "embedded NUL",
        })
    }
}

impl std::error::Error for Syntax {}

#[derive(Clone, Copy)]
enum FileKind {
    Directory,
    Device,
    Regular,
}

#[derive(Clone, Copy)]
enum Operator {
    Or,
    And,
    Not,
    Neg,
    List,
    Test(Scalar),
    Path(FileKind),
    Regex,
    Reference,
}

#[derive(Clone, Copy)]
enum Term<'a> {
    Number(f64),
    Text(&'a [u8], u8),
    // span includes the call itself. Children occupy the following span-1
    // slots in preorder. Only the parser constructs these bounded ranges.
    Call { op: Operator, span: u8, arity: u8 },
}

/// A compiled, immutable expression. Debug omits literals and patterns.
pub struct Rule<'a> {
    terms: [Term<'a>; parser::LIMIT],
    len: usize,
    needs: Needs,
}

impl fmt::Debug for Rule<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Rule")
            .field("terms", &self.len)
            .field("needs", &self.needs)
            .finish_non_exhaustive()
    }
}

impl<'a> Rule<'a> {
    /// Compile the whole expression. Returns a syntax error on malformed
    /// atoms, including any expression beyond the upstream 30-term limit.
    pub fn compile(source: &'a [u8]) -> Result<Self, Syntax> {
        parser::compile(source)
    }

    /// The statically visible configuration and OS capabilities.
    pub fn needs(&self) -> Needs {
        self.needs
    }

    /// Evaluate with OpenWrt defaults. Only reaching a UCI predicate
    /// creates a context, shared by that one evaluation and then dropped.
    pub fn validate(&self, value: &[u8]) -> Option<Kind> {
        let mut ctx = None;
        self.evaluate(value, &mut |args, v| {
            reference(ctx.get_or_insert_with(Context::new), args, v)
        })
    }

    /// Use the caller's packages, saved deltas, paths and I/O budget.
    /// Referenced packages are loaded if missing, not refreshed. Reuse an
    /// existing snapshot only where that is the caller's intended contract.
    pub fn validate_in(&self, value: &[u8], context: &mut Context<'_>) -> Option<Kind> {
        self.evaluate(value, &mut |args, v| reference(context, args, v))
    }

    /// Reject a non-pure program *before* evaluating (even beneath `not`).
    pub fn validate_pure(&self, value: &[u8]) -> Result<Option<Kind>, Needs> {
        if self.needs != Needs::default() {
            return Err(self.needs);
        }
        Ok(self.evaluate(value, &mut |_, _| false))
    }

    fn evaluate(&self, value: &[u8], lookup: &mut Lookup<'_>) -> Option<Kind> {
        if value.is_empty() || value.contains(&0) {
            return None;
        }
        let mut evaluation = Evaluation { last: None, lookup };
        // Top-level comma-separated expressions have an implicit OR.
        if siblings(&self.terms[..self.len]).any(|term| evaluation.test(term, value)) {
            evaluation.last
        } else {
            None
        }
    }
}

/// One-shot dt_parse equivalent with explicit syntax errors instead of
/// printing diagnostics. As upstream, absent/empty values short-circuit.
pub fn check(source: &[u8], value: &[u8]) -> Result<Option<Kind>, Syntax> {
    if value.is_empty() {
        return Ok(None);
    }
    Ok(Rule::compile(source)?.validate(value))
}

#[derive(Clone, Copy)]
struct Arguments<'s, 'a> {
    raw: &'s [Term<'a>],
    arity: u8,
}

impl<'a> Arguments<'_, 'a> {
    // Combinators follow complete subexpressions. Primitive parameters
    // index literal slots directly, bounded also by the number of children.
    fn parameter(self, i: u8) -> Option<Term<'a>> {
        (i < self.arity).then(|| self.raw[usize::from(i)])
    }

    fn number(self, i: u8) -> Option<i32> {
        match self.parameter(i)? {
            Term::Number(n) => Some(n as i32),
            _ => None,
        }
    }

    fn text(self, i: u8) -> Option<&'a [u8]> {
        match self.parameter(i)? {
            Term::Text(raw, _) => Some(raw),
            _ => None,
        }
    }
}

type Expression<'s, 'a> = (Term<'a>, Arguments<'s, 'a>);

fn siblings<'s, 'a>(mut terms: &'s [Term<'a>]) -> impl Iterator<Item = Expression<'s, 'a>> {
    std::iter::from_fn(move || {
        let (&head, rest) = terms.split_first()?;
        let (size, arity) = match head {
            Term::Call { span, arity, .. } => (usize::from(span) - 1, arity),
            _ => (0, 0),
        };
        let (raw, tail) = rest.split_at(size);
        terms = tail;
        Some((head, Arguments { raw, arity }))
    })
}

type Lookup<'c> = dyn FnMut(Arguments<'_, '_>, &[u8]) -> bool + 'c;

// Truth and conversion type are independent. In particular NOT can
// succeed without setting a type, and an earlier child of AND may have
// classified the value even if a later child failed.
struct Evaluation<'c> {
    last: Option<Kind>,
    lookup: &'c mut Lookup<'c>,
}

impl Evaluation<'_> {
    fn test(&mut self, (term, args): Expression<'_, '_>, value: &[u8]) -> bool {
        use Operator::*;
        let kind = match term {
            Term::Number(n) => (scalar::float(value) == Some(n)).then_some(Kind::Number),
            Term::Text(raw, quote) => literal(raw, quote, value).then_some(Kind::String),
            Term::Call { op, .. } => match op {
                Or => return siblings(args.raw).any(|e| self.test(e, value)),
                And => return siblings(args.raw).all(|e| self.test(e, value)),
                Not => {
                    return siblings(args.raw)
                        .next()
                        .is_some_and(|e| !self.test(e, value))
                }
                Neg => {
                    let v = value.strip_prefix(b"!").map_or(value, |rest| {
                        &rest[rest.iter().take_while(|&&b| parser::space(b)).count()..]
                    });
                    return siblings(args.raw).next().is_some_and(|e| self.test(e, v));
                }
                List => {
                    let Some(first) = siblings(args.raw).next() else {
                        return false;
                    };
                    return value
                        .split(|b| matches!(b, b' ' | b'\t'))
                        .filter(|s| !s.is_empty())
                        .all(|word| self.test(first, word));
                }
                Test(predicate) => predicate.check(value, args),
                Path(kind) => path_matches(kind, value).then_some(Kind::String),
                Regex => args
                    .text(0)
                    .filter(|pattern| regex(pattern, value))
                    .map(|_| Kind::String),
                Reference => (self.lookup)(args, value).then_some(Kind::String),
            },
        };
        if let Some(kind) = kind {
            self.last = Some(kind);
            true
        } else {
            false
        }
    }
}

fn literal(raw: &[u8], quote: u8, value: &[u8]) -> bool {
    let mut text = raw.iter().copied();
    let mut value = value.iter();
    while let Some(c) = text.next() {
        let decoded = if c == b'\\' { text.next() } else { Some(c) };
        if value.next().copied() != decoded {
            return false;
        }
    }
    // dt_test_string also compares the closing delimiter at the endpoint.
    value.as_slice().is_empty() || value.as_slice() == [quote]
}

fn path_matches(kind: FileKind, value: &[u8]) -> bool {
    let Ok(meta) = std::fs::metadata(OsStr::from_bytes(value)) else {
        return false;
    };
    match kind {
        FileKind::Directory => meta.is_dir(),
        FileKind::Regular => meta.is_file(),
        FileKind::Device => meta.file_type().is_char_device() || meta.file_type().is_block_device(),
    }
}

fn regex(expression: &[u8], value: &[u8]) -> bool {
    // No implicit grouping: ^a|b$ is not ^(a|b)$. No DSL unescaping here.
    let mut pattern = Vec::with_capacity(expression.len() + 3);
    pattern.push(b'^');
    pattern.extend_from_slice(expression);
    pattern.push(b'$');
    regex_matches_bytes(value, pattern)
}

fn reference(ctx: &mut Context<'_>, args: Arguments<'_, '_>, value: &[u8]) -> bool {
    let Some(package) = args.text(0).and_then(|b| std::str::from_utf8(b).ok()) else {
        return false;
    };
    let Some(selector) = args.text(1) else {
        return false;
    };
    let option = args.text(2);
    let kind = selector.strip_prefix(b"@");
    if kind.is_none() && option.is_none() {
        return false;
    }
    let Some(p) = ctx
        .find_package(package)
        .or_else(|| crate::file::load(ctx, package).ok())
    else {
        return false;
    };
    // A type+option lookup performs a second package lookup by name.
    // A file path and its package basename are different keys.
    if kind.is_some() && option.is_some() && ctx.root[p].name != package {
        return false;
    }
    ctx.root[p].sections.iter().any(|section| {
        let selected = match kind {
            Some(ty) => section.ty.as_bytes() == ty,
            None => section.name.as_bytes() == selector,
        };
        if !selected {
            return false;
        }
        let Some(name) = option else {
            return section.name.as_bytes() == value;
        };
        section.options.iter().any(|o| {
            o.name.as_bytes() == name
                && match &o.value {
                    OptionValue::Str(v) => v.as_slice() == value,
                    OptionValue::List(list) => list.iter().any(|v| v.as_slice() == value),
                }
        })
    })
}

#[cfg(test)]
mod tests;
