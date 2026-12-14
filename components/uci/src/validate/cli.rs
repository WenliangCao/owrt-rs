//! The only shell-producing boundary. Keep byte-valued input and the
//! independent stdout, stderr and status contracts of validate_data.
use super::{check, scalar::boolean_output, Field, Kind, Origin, Syntax};
use crate::{Context, Section};
use std::io::{self, BufWriter, Write};

const FAILURE: i32 = 255;

// Single-value calls normally produce only a diagnostic on stderr.
// Do not initialize stdout's line buffer until there is something to write.
#[derive(Default)]
struct Output(Option<io::StdoutLock<'static>>);

impl Write for Output {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.0
            .get_or_insert_with(|| io::stdout().lock())
            .write(data)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.as_mut().map_or(Ok(()), Write::flush)
    }
}

/// The first argument is `argv[0]`. Return the process status to the libc adapter.
pub fn command(argv: &[&[u8]]) -> i32 {
    // stdout is already line-buffered. Coalesce only the short diagnostic
    // fragments; registration does not write stderr at all.
    let mut out = Output::default();
    let describe = matches!(argv, [_, _, _, section, _, ..] if section.is_empty());
    let mut err = BufWriter::with_capacity(if describe { 0 } else { 256 }, io::stderr());
    run(argv, &mut out, &mut err)
        .and_then(|code| {
            err.flush()?;
            out.flush()?;
            Ok(code)
        })
        .unwrap_or(FAILURE)
}

fn pieces(w: &mut dyn Write, fragments: &[&[u8]]) -> io::Result<()> {
    for s in fragments {
        w.write_all(s)?;
    }
    Ok(())
}

fn classified(out: &mut dyn Write, result: Result<Option<Kind>, Syntax>) -> io::Result<bool> {
    match result {
        Ok(kind) => Ok(kind.is_some()),
        Err(error) => {
            writeln!(out, "Syntax error, {error}")?;
            Ok(false)
        }
    }
}

fn truth(valid: bool) -> &'static [u8] {
    if valid {
        b"true"
    } else {
        b"false"
    }
}

pub(super) fn run(argv: &[&[u8]], out: &mut dyn Write, err: &mut dyn Write) -> io::Result<i32> {
    match argv {
        [_, expression, value] => {
            let valid = classified(out, check(expression, value))?;
            pieces(
                err,
                &[expression, b" - ", value, b" = ", truth(valid), b"\n"],
            )?;
            Ok(i32::from(!valid))
        }
        [_, package, kind, section, option, rest @ ..] => {
            let fields = std::iter::once(option).chain(rest).copied();
            if section.is_empty() {
                describe(out, package, kind, fields)?;
                return Ok(0);
            }
            let mut context = Context::new();
            let Some(index) = std::str::from_utf8(package)
                .ok()
                .and_then(|name| crate::file::load(&mut context, name).ok())
            else {
                return Ok(FAILURE);
            };
            // Literal section name, never @type[index]. The argv type
            // labels descriptions; it is not a filter in this mode.
            // An explicit path loads under its basename. A subsequent
            // lookup by the original path cannot resolve that package.
            let selected = context.root[index].sections.iter().find(|s| {
                context.root[index].name.as_bytes() == *package && s.name.as_bytes() == *section
            });
            let mut status = 0;
            for tuple in fields {
                let Some(field) = Field::parse(tuple).filter(|f| identifier(f.name())) else {
                    pieces(err, &[tuple, b" is not a valid option\n"])?;
                    status = FAILURE;
                    continue;
                };
                if !render(out, err, package, section, selected, field)? {
                    status = FAILURE;
                }
            }
            Ok(status)
        }
        _ => {
            let name = argv.first().copied().unwrap_or(b"validate_data");
            pieces(err, &[name, b" <datatype> <value>\t- validate a value against a type\n",
                name, b" <package> <section_type> <section_name> 'option:datatype:default' 'option:datatype:default' ...\n"])?;
            Ok(FAILURE)
        }
    }
}

fn identifier(name: &[u8]) -> bool {
    name.first().is_some_and(|b| !b.is_ascii_digit())
        && std::str::from_utf8(name).is_ok_and(crate::ops::validate_name)
}

fn describe<'a>(
    out: &mut dyn Write,
    package: &[u8],
    kind: &[u8],
    tuples: impl Iterator<Item = &'a [u8]>,
) -> io::Result<()> {
    out.write_all(b"json_add_object; ")?;
    describe_pair(out, b"package", package)?;
    describe_pair(out, b"type", kind)?;
    out.write_all(b"json_add_object \"data\"; ")?;
    for field in tuples.filter_map(Field::parse) {
        describe_pair(out, field.name(), field.expression())?;
    }
    out.write_all(b"json_close_object; json_close_object; ")
}

fn describe_pair(out: &mut dyn Write, name: &[u8], value: &[u8]) -> io::Result<()> {
    out.write_all(b"json_add_string \"")?;
    double_quoted(out, name)?;
    out.write_all(b"\" \"")?;
    double_quoted(out, value)?;
    out.write_all(b"\"; ")
}

// Preserve upstream spelling for init scripts (including or("tcp","udp")).
// Only permit a balanced unquoted span of plain word bytes. Otherwise
// encode the entire field as literal data inside its surrounding quotes.
fn ordinary(value: &[u8]) -> bool {
    let mut quoted = true;
    let ordinary = value.iter().enumerate().all(|(i, &b)| match b {
        b'"' => {
            quoted = !quoted;
            true
        }
        b'$' | b'`' => false,
        b'\\' => {
            quoted
                && value
                    .get(i + 1)
                    .is_some_and(|c| !matches!(c, b'\\' | b'"' | b'$' | b'`' | b'\n'))
        }
        _ => quoted || plain(b),
    });
    ordinary && quoted
}

/// Only this small grammar can lose quote delimiters in a legacy registration.
/// Everything else uses the fully literal encoding below.
pub(super) fn registered(value: &str) -> std::borrow::Cow<'_, str> {
    if value.contains('"') && ordinary(value.as_bytes()) {
        std::borrow::Cow::Owned(value.replace('"', ""))
    } else {
        std::borrow::Cow::Borrowed(value)
    }
}

fn double_quoted(out: &mut dyn Write, value: &[u8]) -> io::Result<()> {
    if ordinary(value) {
        return out.write_all(value);
    }
    for &b in value {
        if matches!(b, b'\\' | b'"' | b'$' | b'`') {
            out.write_all(b"\\")?;
        }
        out.write_all(&[b])?;
    }
    Ok(())
}

pub(super) fn render(
    out: &mut dyn Write,
    err: &mut dyn Write,
    package: &[u8],
    section: &[u8],
    selected: Option<&Section>,
    field: Field<'_>,
) -> io::Result<bool> {
    let mut last_valid = false;
    let mut list = false;
    for value in field.values(selected) {
        if let Origin::List(index) = value.origin() {
            list = true;
            if index == 0 {
                pieces(out, &[field.name(), b"="])?;
            } else {
                out.write_all(b"\\ ")?;
            }
        }
        classified(out, value.result())?;
        last_valid = value.conversion().is_some();
        let data = value.bytes().unwrap_or_default();
        match value.conversion() {
            Some(kind) if !data.is_empty() => {
                if !list {
                    pieces(out, &[field.name(), b"="])?;
                }
                shell_value(out, kind, data)?;
                if !list {
                    out.write_all(b"; ")?;
                }
            }
            _ if !list => pieces(out, &[b"unset -v ", field.name(), b"; "])?,
            _ => {}
        }
        pieces(err, &[package, b".", section, b".", field.name()])?;
        match value.origin() {
            Origin::Default => pieces(
                err,
                &[
                    b" is unset and defaults to ",
                    field.expression(),
                    b" ",
                    value.bytes().unwrap_or(b"(null)"),
                    b"\n",
                ],
            )?,
            Origin::List(_) | Origin::Scalar => {
                if let Origin::List(index) = value.origin() {
                    write!(err, "[{index}]")?;
                }
                pieces(
                    err,
                    &[
                        b"=",
                        data,
                        b" validates as ",
                        field.expression(),
                        b" with ",
                        truth(last_valid),
                        b"\n",
                    ],
                )?;
            }
        }
    }
    if list {
        out.write_all(b"; ")?;
    }
    // Upstream status is based on the last nonempty member, not all().
    Ok(last_valid)
}

fn plain(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-' | b'+' | b'!')
}

fn shell_value(out: &mut dyn Write, kind: Kind, value: &[u8]) -> io::Result<()> {
    match kind {
        Kind::Bool => out.write_all(boolean_output(value)),
        Kind::Number if value.iter().copied().all(plain) => out.write_all(value),
        // A successful nested predicate can classify a compound value as
        // numeric. Never emit compound data as executable shell syntax.
        Kind::Number | Kind::String => {
            out.write_all(b"'")?;
            for (i, part) in value.split(|&b| b == b'\'').enumerate() {
                if i != 0 {
                    out.write_all(b"'\"'\"'")?;
                }
                out.write_all(part)?;
            }
            out.write_all(b"'")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::identifier;

    #[test]
    fn simple_results_never_initialize_stdout() {
        for value in [b"yes".as_slice(), b"wrong"] {
            let mut out = super::Output::default();
            let mut err = Vec::new();
            super::run(&[b"validate_data", b"bool", value], &mut out, &mut err).unwrap();
            std::io::Write::flush(&mut out).unwrap();
            assert!(out.0.is_none());
            assert!(!err.is_empty());
        }
    }

    #[test]
    fn only_shell_identifiers_can_be_exported() {
        for name in [b"_".as_slice(), b"valid", b"server_1"] {
            assert!(identifier(name));
        }
        for name in [
            b"".as_slice(),
            b"0",
            b"1_option",
            b"two words",
            b"not-a-name",
            b"\xff",
        ] {
            assert!(!identifier(name));
        }
    }
}
