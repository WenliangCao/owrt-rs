//! Borrowed tuple descriptions, and scalar/list/default selection. Shell
//! rendering is intentionally outside this API.
use super::{Kind, Rule, Syntax};
use crate::{OptionValue, Section};
use std::fmt;

/// One option description. Registration is not evaluation: unknown rules
/// must survive a describe operation even when they cannot be executed.
#[derive(Clone, Copy)]
pub struct Field<'a> {
    name: &'a [u8],
    expression: &'a [u8],
    default: Option<&'a [u8]>,
}

impl fmt::Debug for Field<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Field")
            .field("has_default", &self.default.is_some())
            .finish_non_exhaustive()
    }
}

/// Origin of one admitted or rejected value.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Origin {
    Scalar,
    /// Zero-based index among nonempty elements.
    List(usize),
    /// Absent option, empty scalar or no nonempty list elements.
    Default,
}

/// An inspected value. Unlike CLI exit status, this exposes every list
/// rejection, as well as a syntax error hidden by default coercion.
pub struct Value<'a> {
    origin: Origin,
    bytes: Option<&'a [u8]>,
    result: Result<Option<Kind>, Syntax>,
}

impl fmt::Debug for Value<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Value")
            .field("origin", &self.origin)
            .field("result", &self.result)
            .finish_non_exhaustive()
    }
}

impl<'a> Value<'a> {
    /// Origin, independently of whether validation succeeded.
    pub fn origin(&self) -> Origin {
        self.origin
    }

    /// Unmodified configuration bytes, or the supplied default if any.
    pub fn bytes(&self) -> Option<&'a [u8]> {
        self.bytes
    }

    /// Result before default coercion. Empty values are not evaluated.
    pub fn result(&self) -> Result<Option<Kind>, Syntax> {
        self.result
    }

    /// The CLI treats a rejected, empty or absent default as a string.
    pub fn conversion(&self) -> Option<Kind> {
        self.result
            .ok()
            .flatten()
            .or_else(|| (self.origin == Origin::Default).then_some(Kind::String))
    }
}

impl<'a> Field<'a> {
    /// Parse without unescaping or evaluating. None means no separator or
    /// embedded NUL. The legacy cursor skips a byte after each delimiter,
    /// and a third delimiter ends the default. Never scan past the tuple.
    pub fn parse(input: &'a [u8]) -> Option<Self> {
        if input.contains(&0) {
            return None;
        }
        let mut i = 0;
        let mut separators = std::iter::from_fn(|| {
            while let Some(&b) = input.get(i) {
                let position = i;
                i += 1;
                if matches!(b, b'\\' | b':') {
                    i += 1;
                }
                if b == b':' {
                    return Some(position);
                }
            }
            None
        });
        let first = separators.next()?;
        let second = separators.next();
        let name = &input[..first];
        let expression = &input[first + 1..second.unwrap_or(input.len())];
        let default = second.map(|i| &input[i + 1..separators.next().unwrap_or(input.len())]);
        Some(Self {
            name,
            expression,
            default,
        })
    }

    /// Option key without the colon. This is data, not a shell identifier.
    pub fn name(&self) -> &'a [u8] {
        self.name
    }

    /// Rule description, without the default.
    pub fn expression(&self) -> &'a [u8] {
        self.expression
    }

    /// Defaults are runtime data and never part of a registration.
    pub fn default_value(&self) -> Option<&'a [u8]> {
        self.default
    }

    /// Text pair for direct blobmsg registration, without shell expansion
    /// or JSON reconstruction. Non-UTF-8 data is not a procd text rule.
    pub fn description(&self) -> Option<(&'a str, &'a str)> {
        Some((
            std::str::from_utf8(self.name).ok()?,
            std::str::from_utf8(self.expression).ok()?,
        ))
    }

    /// The text that reaches procd *after* the compatibility command has
    /// been interpreted. Use this instead of [`Self::description`] when
    /// migrating existing declarations. Never evaluate this display form
    /// as a rule: the legacy shell removes some double-quote delimiters.
    /// No string allocation when both fields can be borrowed.
    pub fn registered_description(
        &self,
    ) -> Option<(std::borrow::Cow<'a, str>, std::borrow::Cow<'a, str>)> {
        let (key, value) = self.description()?;
        Some((super::cli::registered(key), super::cli::registered(value)))
    }

    /// Inspect one already-resolved section, in UCI order. A missing
    /// section selects the default. Cross-package rules use the default
    /// context per value, as in the CLI; for custom paths see [`Rule::validate_in`].
    pub fn values<'b>(&'b self, section: Option<&'b Section>) -> impl Iterator<Item = Value<'b>>
    where
        'a: 'b,
    {
        let option =
            section.and_then(|s| s.options.iter().find(|o| o.name.as_bytes() == self.name));
        let (values, list) = match option.map(|o| &o.value) {
            Some(OptionValue::List(items)) => (items.as_slice(), true),
            Some(OptionValue::Str(value)) => (std::slice::from_ref(value), false),
            None => (&[][..], false),
        };
        let mut values = values
            .iter()
            .map(|b| b.as_slice())
            .filter(|v| !v.is_empty())
            .peekable();
        let fallback = values
            .peek()
            .is_none()
            .then_some((Origin::Default, self.default));
        let rule = Rule::compile(self.expression);
        values
            .enumerate()
            .map(move |(i, v)| {
                (
                    if list {
                        Origin::List(i)
                    } else {
                        Origin::Scalar
                    },
                    Some(v),
                )
            })
            .chain(fallback)
            .map(move |(origin, bytes)| {
                let result = match bytes {
                    None | Some([]) => Ok(None),
                    Some(v) => rule.as_ref().map(|rule| rule.validate(v)).map_err(|e| *e),
                };
                Value {
                    origin,
                    bytes,
                    result,
                }
            })
    }
}
