//! The page edits feed files via the authenticated file API. Index and
//! package commands retain the separate cgi-io executable ACL.
mod feeds;
mod render;
mod upload;

use crate::{
    bus::{Call, string},
    cgi::{Request, Response, Status},
    direct,
    packages::{self, Manager},
    page::Page,
    session::Session,
};
use owrt_ubus::json::{Json, parse_unique};

pub use render::view;
pub const PATH: &str = "admin/system/package-manager";

impl Manager {
    fn name(self) -> &'static str {
        match self {
            Self::Apk => "apk",
            Self::Opkg => "opkg",
        }
    }
}

fn package(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 255
        && !s.starts_with('-')
        && s != "."
        && s != ".."
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"+_-.:@".contains(&b))
}
fn source(s: &str) -> bool {
    if package(s) {
        return true;
    }
    let Some(rest) = s
        .strip_prefix("https://")
        .or_else(|| s.strip_prefix("http://"))
    else {
        return false;
    };
    let Some((host, path)) = rest.split_once('/') else {
        return false;
    };
    !host.is_empty()
        && !path.is_empty()
        && !host.contains('@')
        && s.len() <= 2048
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._~:/?#[]@!&+=%,".contains(&b))
}

// Only these constructors can produce the command field for cgi-exec.
// Never accept a program, shell expression, option string or local path.
pub(crate) struct Invocation(String);
impl Invocation {
    pub fn encoded(self) -> String {
        self.0
    }
    fn new(verb: &str) -> Self {
        Self(format!("{}%20{verb}", packages::ENTRY))
    }
    fn add(&mut self, word: &str) -> Result<(), Status> {
        use std::fmt::Write as _;
        self.0.push_str("%20");
        for b in word.bytes() {
            if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) {
                self.0.push(b as char);
            } else {
                let _ = write!(self.0, "%{b:02X}");
            }
            if self.0.len() > 3900 {
                return Err(Status::Bad);
            }
        }
        Ok(())
    }
    fn edit(verb: &str, args: &[Json]) -> Result<Self, Status> {
        let mut cmd = Self::new(verb);
        match (verb, args) {
            ("update", []) => {}
            ("remove", [Json::Str(name), Json::Bool(automatic)]) if package(name) => {
                cmd.add("--force-removal-of-dependent-packages")?;
                if *automatic {
                    cmd.add("--autoremove")?;
                }
                cmd.add(name)?;
            }
            (
                "install" | "upgrade",
                [
                    Json::Str(name),
                    Json::Bool(overwrite),
                    Json::Array(translations),
                ],
            ) if package(name)
                || (verb == "install"
                    && !*overwrite
                    && translations.is_empty()
                    && source(name)) =>
            {
                if *overwrite {
                    cmd.add("--force-overwrite")?;
                }
                for item in translations {
                    let lang = item
                        .as_str()
                        .filter(|n| package(n) && n.starts_with("luci-i18n-"))
                        .ok_or(Status::Bad)?;
                    cmd.add(lang)?;
                }
                cmd.add(name)?;
            }
            _ => return Err(Status::Bad),
        }
        Ok(cmd)
    }
}

pub fn submit(
    req: &Request,
    bus: &mut impl Call,
    s: &Session,
    writable: bool,
) -> Result<Response, Status> {
    let manager = Manager::current();
    if let Some((kind, len)) = req.upload {
        req.action(&s.token, 0)?;
        if !writable {
            return Err(Status::Forbidden);
        }
        if kind != b'P' {
            return Err(Status::Bad);
        }
        return upload::receive(bus, s, manager, len);
    }
    let command =
        parse_unique(req.submission(&s.token, "command")?.as_bytes()).map_err(|_| Status::Bad)?;
    let [Json::Str(verb), args @ ..] = command.as_array().ok_or(Status::Bad)? else {
        return Err(Status::Bad);
    };
    match (verb.as_str(), args) {
        ("space", []) => {
            let mounts = s
                .invoke(bus, "luci", "getMountPoints", [])
                .map_err(Status::Ubus)?;
            let list = mounts
                .get("result")
                .and_then(Json::as_array)
                .ok_or(Status::Unavailable)?;
            // The original view takes the first root or overlay record.
            let m = list.iter().find(|m| {
                matches!(
                    m.get("mount").and_then(Json::as_str),
                    Some("/" | "/overlay")
                )
            });
            let amount = |k: &str| m.and_then(|v| v.get(k)).cloned().unwrap_or(Json::Int(0));
            Ok(Response::json(
                Json::Array(vec![amount("size"), amount("free")]).to_bytes(),
            ))
        }
        ("list-installed" | "list-available", []) => direct::package(s, Invocation::new(verb)),
        ("config", []) => feeds::load(bus, s, manager),
        _ if !writable => Err(Status::Forbidden),
        ("save", [Json::Str(version), Json::Array(files)]) => {
            feeds::save(bus, s, manager, version, files)
        }
        ("cancel" | "confirm", [Json::Str(ticket)]) => {
            upload::finish(bus, s, manager, ticket, verb == "confirm")
        }
        _ => direct::package(s, Invocation::edit(verb, args)?),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn edit(data: &str) -> Option<String> {
        let args = parse_unique(data.as_bytes()).ok()?;
        let [Json::Str(op), rest @ ..] = args.as_array()? else {
            return None;
        };
        Invocation::edit(op, rest).ok().map(Invocation::encoded)
    }
    #[test]
    fn closed_operations_preserve_argument_order_and_encode_delimiters() {
        assert_eq!(
            edit(r#"["install","luci-app-example",true,["luci-i18n-example-zh-cn"]]"#).unwrap(),
            "/usr/libexec/package-manager-call%20install%20--force-overwrite%20luci-i18n-example-zh-cn%20luci-app-example"
        );
        assert!(
            edit(r#"["remove","kmod-test",true]"#)
                .unwrap()
                .ends_with("%20--force-removal-of-dependent-packages%20--autoremove%20kmod-test")
        );
        assert!(
            edit(r#"["install","https://demo.invalid/a.apk?a=b&x=1+2",false,[]]"#)
                .unwrap()
                .ends_with("%3Fa%3Db%26x%3D1%2B2")
        );
        for bad in [
            r#"["remove","--flag",false]"#,
            r#"["install","/tmp/upload.apk",false,[]]"#,
            r#"["install","pkg",false,["other"]]"#,
            r#"["install","a b",false,[]]"#,
            r#"["update","extra"]"#,
            r#"["upgrade","https://example.invalid/test",false,[]]"#,
            r#"["install","file:///tmp/abc",false,[]]"#,
        ] {
            assert!(edit(bad).is_none(), "{bad}");
        }
        let mut cmd = Invocation::new("install");
        assert!(cmd.add(&"x".repeat(4096)).is_err());
    }
}
