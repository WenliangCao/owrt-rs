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

impl Field {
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
        let value = text(input, self.name)
            .filter(|s| !s.contains('\0'))
            .ok_or(Status::Bad)?;
        let previous = text(row, self.name);
        let next = match self.kind {
            Kind::Flag {
                on,
                off,
                default,
                keep,
            } => {
                let set = match value {
                    "1" => true,
                    "0" => false,
                    _ => return Err(Status::Bad),
                };
                (keep || set != default).then_some(if set { on } else { off })
            }
            Kind::Network { .. } => {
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
            Kind::Port => {
                if check::invalid(self.name, value).is_some() {
                    return Err(Status::Bad);
                }
                (!value.is_empty()).then_some(value)
            }
        };
        Ok(next.map(string))
    }
}
