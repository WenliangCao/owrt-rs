//! cli.c: uci_show_value, uci_show_option, uci_show_section, uci_show_package
//! and uci_lookup_section_ref.  Lives in the library so a caller such as
//! reload-config can normalize a package in-process and get byte for byte what
//! `uci show <tuple>` prints, without spawning the CLI.

use crate::context::Context;
use crate::error::{Error, Result};
use crate::model::{Opt, OptionValue, Package, Ptr, Section};
use crate::ops;
use std::fmt::Write as _;
use std::io::Write;

/// Formatting options for `uci show`.
pub struct Show {
    /// CLI_FLAG_SHOW_EXT: anonymous sections print as `@type[index]`.
    pub extended: bool,
    /// `-d <str>`: separator between list items.
    pub delimiter: Vec<u8>,
}

/// `'…'` with each `'` written as `'\''`.
pub fn print_value(out: &mut impl Write, v: &[u8]) {
    let _ = out.write_all(b"'");
    let _ = crate::export::write_escaped(out, v);
    let _ = out.write_all(b"'");
}

// This prefix occurs once per output line. Write the borrowed byte slices
// directly rather than invoking a formatter for every option.
fn write_prefix(out: &mut impl Write, p: &Package, name: &str) {
    let _ = out.write_all(p.name.as_bytes());
    let _ = out.write_all(b".");
    let _ = out.write_all(name.as_bytes());
}

impl Show {
    pub fn new(extended: bool, delimiter: &[u8]) -> Show {
        Show {
            extended,
            delimiter: delimiter.to_vec(),
        }
    }

    /// uci_show_value
    pub fn value(&self, out: &mut impl Write, value: &OptionValue, quote: bool) {
        match value {
            OptionValue::Str(s) => {
                if quote {
                    print_value(out, s);
                } else {
                    let _ = out.write_all(s);
                }
            }
            OptionValue::List(items) => {
                for (i, item) in items.iter().enumerate() {
                    if i != 0 {
                        let _ = out.write_all(&self.delimiter);
                    }
                    if quote
                        || item
                            .iter()
                            .any(|&b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
                    {
                        print_value(out, item);
                    } else {
                        let _ = out.write_all(item);
                    }
                }
            }
        }
        let _ = out.write_all(b"\n");
    }

    /// A direct option lookup prints the actual section name, even for an
    /// extended tuple. Only whole-package output substitutes an anonymous label.
    pub fn option(&self, out: &mut impl Write, p: &Package, s: &Section, oidx: usize, quote: bool) {
        self.write_option(out, p, &s.name, &s.options[oidx], quote);
    }

    fn write_option(&self, out: &mut impl Write, p: &Package, name: &str, opt: &Opt, quote: bool) {
        write_prefix(out, p, name);
        let _ = out.write_all(b".");
        let _ = out.write_all(opt.name.as_bytes());
        let _ = out.write_all(b"=");
        self.value(out, &opt.value, quote);
    }

    /// Render a directly requested section using its actual name.
    pub fn section(&self, out: &mut impl Write, p: &Package, s: &Section) {
        self.write_section(out, p, s, &s.name);
    }

    fn write_section(&self, out: &mut impl Write, p: &Package, s: &Section, name: &str) {
        write_prefix(out, p, name);
        let _ = out.write_all(b"=");
        let _ = out.write_all(s.ty.as_bytes());
        let _ = out.write_all(b"\n");
        for opt in &s.options {
            self.write_option(out, p, name, opt, true);
        }
    }

    /// Render a package. Counters borrow type names for this call only and
    /// cannot leak a previous package's label into a later tuple lookup.
    pub fn package(&mut self, out: &mut impl Write, p: &Package) {
        let mut counters = Vec::<(&str, usize)>::new();
        let mut label = String::new();
        for s in &p.sections {
            if !self.extended {
                self.section(out, p, s);
                continue;
            }
            // Named sections occupy an index too.
            // The common case is a handful of types. Borrow the names instead
            // of keeping a second owned copy of each one.
            let index = match counters.iter_mut().find(|(ty, _)| *ty == s.ty) {
                Some((_, n)) => {
                    *n += 1;
                    *n
                }
                None => {
                    counters.push((&s.ty, 0));
                    0
                }
            };
            if s.anonymous {
                label.clear();
                write!(label, "@{}[{index}]", s.ty).expect("writing to a String cannot fail");
                self.write_section(out, p, s, &label);
            } else {
                self.section(out, p, s);
            }
        }
    }
}

/// `uci show <tuple>` exactly as cli.c's package_cmd(CMD_SHOW) does it: an
/// extended lookup, UCI_ERR_NOTFOUND when the tuple does not resolve
/// completely, then the package, section or option it names.  Nothing is
/// written before the lookup has succeeded, so an `Err` leaves `out`
/// untouched -- the empty normalized entry contract C-03 describes.
pub fn tuple(ctx: &mut Context, tuple: &[u8], show: &mut Show, out: &mut impl Write) -> Result<()> {
    let mut ptr = Ptr::default();
    ops::lookup_ptr(ctx, &mut ptr, Some(tuple), true)?;
    if !ptr.complete() {
        return Err(Error::NotFound);
    }
    let p = &ctx.root[ptr.p.ok_or(Error::NotFound)?];
    match (ptr.s, ptr.o) {
        (Some(sidx), Some(oidx)) => show.option(out, p, &p.sections[sidx], oidx, true),
        (Some(sidx), None) => show.section(out, p, &p.sections[sidx]),
        _ => show.package(out, p),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx_with(dir: &std::path::Path, name: &str, text: &str) -> Context<'static> {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join(name), text).unwrap();
        let mut ctx = Context::new();
        ctx.set_confdir(dir.to_str().unwrap());
        ctx.set_conf2dir("");
        ctx
    }

    #[test]
    fn package_prints_like_the_cli() {
        let dir = std::env::temp_dir().join(format!("uci-show-{}", std::process::id()));
        let mut ctx = ctx_with(&dir, "net", "config interface 'lan'\n\toption proto 'static'\n\tlist dns '1.1.1.1'\n\tlist dns 'a b'\nconfig device\n\toption name 'br'\nconfig device\n\toption name 'eth0'\n");
        let mut out = Vec::new();
        tuple(&mut ctx, b"net", &mut Show::new(true, b" "), &mut out).unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "net.lan=interface\nnet.lan.proto='static'\nnet.lan.dns='1.1.1.1' 'a b'\nnet.@device[0]=device\nnet.@device[0].name='br'\nnet.@device[1]=device\nnet.@device[1].name='eth0'\n"
        );
        // a dotted name that does not resolve leaves the output empty (C-03)
        let mut out = Vec::new();
        assert!(tuple(
            &mut ctx,
            b"net.nosuch",
            &mut Show::new(true, b" "),
            &mut out
        )
        .is_err());
        assert!(out.is_empty());
        // one that resolves prints the element (C-03c)
        let mut out = Vec::new();
        tuple(
            &mut ctx,
            b"net.lan.proto",
            &mut Show::new(true, b" "),
            &mut out,
        )
        .unwrap();
        assert_eq!(out, b"net.lan.proto='static'\n");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
