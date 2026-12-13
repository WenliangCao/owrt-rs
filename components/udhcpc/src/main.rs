#![forbid(unsafe_code)]
mod cli;
mod client;
mod hook;
mod options;
mod system;
mod wire;

use std::io;

pub(super) fn start(detach: fn() -> io::Result<()>) -> io::Result<u8> {
    let mut args = std::env::args_os().skip(1).peekable();
    if args.peek().is_some_and(|s| s == "--help") {
        println!("{}", cli::HELP);
        return Ok(0);
    }
    let cfg =
        cli::Config::parse(args).map_err(|why| io::Error::new(io::ErrorKind::InvalidInput, why))?;
    system::run(cfg, detach)
}

#[cfg(test)]
mod fixtures;
#[cfg(test)]
mod tests;

#[cfg(test)]
mod scenarios;

#[cfg(test)]
mod properties;
