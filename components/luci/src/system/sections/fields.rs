//! Widget defaults are not necessarily stored options. In particular,
//! PasswordAuth and redirect_https must be explicit even at their default.
use super::super::check;
use super::{Bindings, Json, Status, string, text};

pub(super) struct Field {
    pub name: &'static str,
    pub title: &'static str,
    pub help: &'static str,
    pub kind: Kind,
}

#[derive(Clone, Copy)]
pub(super) enum Kind {
    Flag {
        on: &'static str,
        off: &'static str,
        default: bool,
        keep: bool,
    },
    Network {
        direct: bool,
    },
    Port,
    Address,
    Rebuilders,
}
const fn flag(default: bool, keep: bool) -> Kind {
    Kind::Flag {
        on: "1",
        off: "0",
        default,
        keep,
    }
}
const fn switch(default: bool, keep: bool) -> Kind {
    Kind::Flag {
        on: "on",
        off: "off",
        default,
        keep,
    }
}

pub(super) const WEB: &[Field] = &[Field {
    name: "redirect_https",
    title: "Redirect to HTTPS",
    help: r#"Enable automatic redirection of <abbr title="Hypertext Transfer Protocol">HTTP</abbr> requests to <abbr title="Hypertext Transfer Protocol Secure">HTTPS</abbr> port."#,
    kind: flag(false, true),
}];
pub(super) const SSH: &[Field] = &[
    Field {
        name: "enable",
        title: "Enable Instance",
        help: r#"Enable <abbr title="Secure Shell">SSH</abbr> service instance"#,
        kind: flag(true, false),
    },
    Field {
        name: "_direct",
        title: "Bind to Interface",
        help: "",
        kind: flag(false, false),
    },
    Field {
        name: "DirectInterface",
        title: "Interface",
        help: "Listen only on the given interface or, if unspecified, on all",
        kind: Kind::Network { direct: true },
    },
    Field {
        name: "Interface",
        title: "Interface",
        help: "Listen on up to 10 IPs on the given interface or, if unspecified, on all interfaces",
        kind: Kind::Network { direct: false },
    },
    Field {
        name: "Port",
        title: "Port",
        help: "",
        kind: Kind::Port,
    },
    Field {
        name: "PasswordAuth",
        title: "Password authentication",
        help: r#"Allow <abbr title="Secure Shell">SSH</abbr> password authentication"#,
        kind: switch(true, true),
    },
    Field {
        name: "RootPasswordAuth",
        title: "Allow root logins with password",
        help: "Allow the <em>root</em> user to log in with password",
        kind: switch(true, false),
    },
    Field {
        name: "GatewayPorts",
        title: "Gateway Ports",
        help: "Allow remote hosts to connect to local SSH forwarded ports",
        kind: switch(false, false),
    },
];

pub(super) const SERVER: &[Field] = &[
    Field {
        name: "url",
        title: "Address",
        help: "Address of the sysupgrade server",
        kind: Kind::Address,
    },
    Field {
        name: "rebuilder",
        title: "Rebuilders",
        help: "Other ASU server instances that rebuild a requested image. Allows to compare checksums and verify that the results are the same.",
        kind: Kind::Rebuilders,
    },
];
pub(super) const CLIENT: &[Field] = &[
    Field {
        name: "login_check_for_upgrades",
        title: "Check for upgrades",
        help: "Check for upgrades whenever the Status -> Overview page is loaded.",
        kind: flag(false, true),
    },
    Field {
        name: "auto_search",
        title: "Search on opening",
        help: "Search for upgrades when opening the Attended Sysupgrade tab",
        kind: flag(true, true),
    },
    Field {
        name: "advanced_mode",
        title: "Advanced Mode",
        help: "Show advanced options like package list modification",
        kind: flag(false, true),
    },
];

// Configuration edits only. These strings are never interpreted as URLs,
// shell commands or markup here. Network policy belongs at the requester.
fn line(s: &str) -> bool {
    !s.chars().any(char::is_control)
}
fn entries(v: &[Json]) -> bool {
    v.iter()
        .all(|item| item.as_str().is_some_and(|s| !s.is_empty() && line(s)))
}

impl Field {
    pub fn accepts(&self, raw: &Json) -> bool {
        match (self.kind, raw) {
            (Kind::Rebuilders, Json::Array(v)) => entries(v),
            (Kind::Address | Kind::Rebuilders, Json::Str(s)) => line(s),
            (_, Json::Str(_)) => true,
            _ => false,
        }
    }
    pub fn active(&self, row: &Json) -> bool {
        match self.kind {
            Kind::Network { direct } => direct == (text(row, "_direct") == Some("1")),
            _ => true,
        }
    }
    pub fn parse(
        &self,
        row: &Json,
        input: &Json,
        links: Option<&Bindings>,
    ) -> Result<Option<Json>, Status> {
        let raw = input.get(self.name).ok_or(Status::Bad)?;
        if !self.accepts(raw) {
            return Err(Status::Bad);
        }
        let scalar = || {
            raw.as_str()
                .filter(|s| !s.contains('\0'))
                .ok_or(Status::Bad)
        };
        let previous = text(row, self.name);
        let next = match self.kind {
            Kind::Flag {
                on,
                off,
                default,
                keep,
            } => {
                let set = match scalar()? {
                    "1" => true,
                    "0" => false,
                    _ => return Err(Status::Bad),
                };
                (keep || set != default).then_some(if set { on } else { off })
            }
            Kind::Network { .. } => {
                let value = scalar()?;
                if !value.is_empty()
                    && previous != Some(value)
                    && !links
                        .into_iter()
                        .flat_map(Bindings::bindings)
                        .any(|(name, _)| name == value)
                {
                    return Err(Status::Bad);
                }
                (self.active(input) && !value.is_empty()).then_some(value)
            }
            Kind::Rebuilders => {
                // DynamicList renders a scalar source as a single item, but
                // its submitted value is always an array, even on a no-op.
                let list = raw.as_array().ok_or(Status::Bad)?;
                return Ok((!list.is_empty()).then(|| raw.clone()));
            }
            Kind::Address | Kind::Port => {
                let value = scalar()?;
                if check::invalid(self.name, value).is_some() {
                    return Err(Status::Bad);
                }
                (!value.is_empty()).then_some(value)
            }
        };
        Ok(next.map(string))
    }
}
