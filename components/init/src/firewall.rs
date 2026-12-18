//! S19 owns two subscriptions but no process instance. Keep fw4 at
//! its existing boundary: the H and V roots do not have the same backend.
use std::io;
use std::os::unix::process::ExitStatusExt;
use std::process::Command;

#[derive(Clone, Copy)]
pub enum Action {
    Boot,
    Start,
    Flush,
    Reload,
    Restart,
}

impl Action {
    fn args(self) -> &'static [&'static str] {
        match self {
            Self::Boot => &["-q", "start"],
            Self::Start => &["start"],
            Self::Flush => &["flush"],
            Self::Reload => &["reload"],
            Self::Restart => &["restart"],
        }
    }

    pub fn run(self) -> u8 {
        match Command::new("/sbin/fw4").args(self.args()).status() {
            Ok(status) => status
                .code()
                .unwrap_or_else(|| 128 + status.signal().unwrap_or(0))
                as u8,
            Err(e) => {
                eprintln!("owrt-init: fw4: {e}");
                if e.kind() == io::ErrorKind::NotFound {
                    127
                } else {
                    126
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        catalog::{UNITS, Unit},
        units,
    };
    use owrt_ubus::{convert, json};
    #[test]
    fn exact_triggers_and_no_daemon() -> io::Result<()> {
        let spec = *UNITS.iter().find(|s| s.unit == Unit::Firewall).unwrap();
        let declaration = units::define(spec, "/etc/rc.d/S19firewall", false, true)?;
        let expected=json::parse(r#"{"name":"firewall","script":"/etc/rc.d/S19firewall","instances":{},"triggers":[
            ["config.change",["if",["eq","package","firewall"],["run_script","/etc/init.d/firewall","reload"]],1000],
            ["service.data.update",["if",["eq","name","firewall"],["run_script","/etc/init.d/firewall","reload"]],1000]
        ]}"#).unwrap();
        assert_eq!(declaration.payload(), convert::object_to_payload(&expected));
        assert_eq!(Action::Boot.args(), ["-q", "start"]);
        assert_eq!(Action::Start.args(), ["start"]);
        assert_eq!(Action::Restart.args(), ["restart"]);
        assert_eq!(Action::Reload.args(), ["reload"]);
        assert_eq!(Action::Flush.args(), ["flush"]);
        Ok(())
    }
}
