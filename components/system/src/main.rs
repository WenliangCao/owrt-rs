//! Independent OpenWrt utility processes sharing one read-only executable.
//!
//! The installed name selects a single operation. There is deliberately no
//! command selector in argv[1]: a caller authorised for one command cannot
//! turn an ordinary data argument into a different applet.

#![forbid(unsafe_code)]

mod ipcalc;
mod network;

use std::io::{self, Write};
use std::path::Path;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args = std::env::args_os().collect::<Vec<_>>();
    let Some(program) = args.first().and_then(|s| s.to_str()) else {
        return ExitCode::from(2);
    };
    let Some(name) = Path::new(program).file_name().and_then(|s| s.to_str()) else {
        return ExitCode::from(2);
    };
    let Some(values) = args
        .iter()
        .skip(1)
        .map(|s| s.to_str())
        .collect::<Option<Vec<_>>>()
    else {
        eprintln!("{name}: invalid argument encoding");
        return ExitCode::FAILURE;
    };
    let mut out = io::BufWriter::new(io::stdout().lock());
    let mut err = io::stderr().lock();
    let code = match name {
        "ipcalc.sh" => ipcalc::run(&values, &mut out, &mut err),
        "ifstatus" | "devstatus" | "ifup" | "ifdown" => {
            network::run(program, name, &values, &mut out, &mut err)
        }
        "dhcp-get-server.sh" if values.first() == Some(&"bound") => {
            use std::os::unix::ffi::OsStrExt;
            let value = std::env::var_os("serverid").unwrap_or_default();
            out.write_all(value.as_bytes())
                .and_then(|()| writeln!(out))
                .map(|()| 0)
        }
        "dhcp-get-server.sh" => Ok(1),
        _ => Ok(127),
    };
    if out.flush().is_err() {
        return ExitCode::FAILURE;
    }
    ExitCode::from(code.unwrap_or(1))
}
