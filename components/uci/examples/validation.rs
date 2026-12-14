//! Differential and timing driver. Read NUL-separated rule/value pairs
//! from stdin. With no arguments emit each libvalidate class and diagnostic;
//! otherwise emit a checksum after N repetitions per pair (optionally reuse
//! a compiled program). This executable is never part of an APK.
#![forbid(unsafe_code)]
use owrt_uci::validate::{check, Kind, Rule, Syntax};
use std::io::{self, BufRead, Write};

fn class(result: Result<Option<Kind>, Syntax>, out: &mut impl Write) -> io::Result<u64> {
    Ok(match result {
        Ok(Some(Kind::String)) => 3,
        Ok(Some(Kind::Number)) => 2,
        Ok(Some(Kind::Bool)) => 1,
        Ok(None) => 0,
        Err(e) => {
            writeln!(out, "Syntax error, {e}")?;
            0
        }
    })
}

fn main() -> io::Result<()> {
    if std::env::args().nth(1).as_deref() == Some("describe") {
        let mut out = io::stdout().lock();
        for arg in std::env::args().skip(2) {
            let field = owrt_uci::validate::Field::parse(arg.as_bytes()).expect("fixture tuple");
            let (key, value) = field.registered_description().expect("text description");
            write!(out, "{key}\0{value}\0")?;
        }
        return Ok(());
    }
    let count = std::env::args()
        .nth(1)
        .map(|s| s.parse::<u32>().expect("repetitions"));
    let mode = std::env::args().nth(2);
    if mode.as_deref() == Some("loaded") {
        let path = std::env::args().nth(3).expect("fixture");
        let mut context = owrt_uci::Context::new();
        owrt_uci::file::load(&mut context, &path).expect("loaded fixture");
        let rule = Rule::compile(b"uci('valbench','@sample')").unwrap();
        let mut sum = 0;
        for _ in 0..count.expect("repetitions") {
            let name = std::hint::black_box(b"one");
            sum += class(Ok(rule.validate_in(name, &mut context)), &mut io::sink())?;
        }
        println!("{sum}");
        return Ok(());
    }
    let reuse = mode.as_deref() == Some("reuse");
    let mut input = io::stdin().lock();
    let mut out = io::BufWriter::new(io::stdout().lock());
    let mut sum = 0u64;
    let (mut text, mut value) = (Vec::new(), Vec::new());
    loop {
        text.clear();
        value.clear();
        if input.read_until(0, &mut text)? == 0 {
            break;
        }
        input.read_until(0, &mut value)?;
        if text.pop() != Some(0) || value.pop() != Some(0) {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        let compiled = reuse.then(|| Rule::compile(&text).expect("well-formed timing case"));
        for _ in 0..count.unwrap_or(1) {
            let bytes = std::hint::black_box(value.as_slice());
            let result = if let Some(rule) = &compiled {
                Ok(rule.validate(bytes))
            } else {
                check(&text, bytes)
            };
            let code = class(result, &mut out)?;
            if count.is_none() {
                writeln!(out, "#{code}")?;
            }
            sum += code;
        }
    }
    if count.is_some() {
        writeln!(out, "{sum}")?;
    }
    out.flush()
}
