use std::fs::File;
use std::io::{self, Write};
use std::os::unix::net::UnixDatagram;

pub trait Logger {
    fn log(&mut self, message: &str);
}

pub struct SyslogLogger {
    socket: Option<UnixDatagram>,
}

impl Default for SyslogLogger {
    fn default() -> Self {
        Self::new()
    }
}

impl SyslogLogger {
    pub fn new() -> Self {
        let socket = UnixDatagram::unbound()
            .and_then(|socket| {
                socket.connect("/dev/log")?;
                Ok(socket)
            })
            .ok();
        Self { socket }
    }

    fn stderr(message: &str) {
        let _ = writeln!(io::stderr(), "warp-failover: {message}");
    }
}

impl Logger for SyslogLogger {
    fn log(&mut self, message: &str) {
        if let Some(socket) = &self.socket {
            let frame = format!("<30>warp-failover: {message}");
            if socket.send(frame.as_bytes()).is_ok() {
                return;
            }
            self.socket = None;
        }
        Self::stderr(message);
    }
}

pub struct StderrLogger;

impl Logger for StderrLogger {
    fn log(&mut self, message: &str) {
        let _ = writeln!(io::stderr(), "warp-failover: {message}");
    }
}

pub fn write_force_file(path: &std::path::Path, value: &str) -> io::Result<()> {
    let mut file = File::create(path)?;
    writeln!(file, "{value}")
}
