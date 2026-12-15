//! Fixed-path text editors share rpcd reads, revisions and writes. There
//! is no general-purpose path, command, environment or argument in a POST.
mod render;
mod units;

use crate::{
    bus::{Call, object, string},
    cgi::{Request, Response, Status},
    page::Page,
    session::Session,
};
use owrt_ubus::{json::Json, status};
use std::hash::{DefaultHasher, Hash, Hasher};

#[derive(Clone, Copy, Eq, PartialEq, Hash)]
pub enum Editor {
    Startup,
    Schedule,
    Firewall,
}

impl Editor {
    pub fn route(path: &str) -> Option<Self> {
        match path {
            "admin/system/startup" => Some(Self::Startup),
            "admin/system/crontab" => Some(Self::Schedule),
            "admin/network/firewall/custom" => Some(Self::Firewall),
            _ => None,
        }
    }
    fn path(self) -> &'static str {
        match self {
            Self::Startup => "/etc/rc.local",
            Self::Schedule => "/etc/crontabs/root",
            Self::Firewall => "/etc/firewall.user",
        }
    }

    fn effect(self) -> Option<(&'static str, &'static str)> {
        match self {
            Self::Startup => None,
            Self::Schedule => Some(("cron", "reload")),
            Self::Firewall => Some(("firewall", "restart")),
        }
    }

    // An optimistic change detector within this binary, not a signature
    // or a replacement for ACL checks. Avoid posting two copies of a file.
    fn revision(self, text: Option<&str>) -> String {
        let mut tag = DefaultHasher::new();
        (self, text).hash(&mut tag);
        format!("{:016x}", tag.finish())
    }

    fn read(self, bus: &mut impl Call, session: &Session) -> Result<Option<String>, Status> {
        let reply = match session.invoke(bus, "file", "read", [("path", string(self.path()))]) {
            Ok(reply) => reply,
            Err(status::NOT_FOUND) => return Ok(None),
            Err(code) => return Err(Status::Ubus(code)),
        };
        // A failed read or non-text file must not become an empty draft.
        let Json::Object(fields) = reply else {
            return Err(Status::Unavailable);
        };
        match fields.into_iter().find(|(name, _)| name == "data") {
            Some((_, Json::Str(text))) if !text.contains('\0') => Ok(Some(text)),
            _ => Err(Status::Unavailable),
        }
    }

    pub fn view(
        self,
        page: &Page<'_>,
        bus: &mut impl Call,
        session: &Session,
        writable: bool,
    ) -> Result<String, Status> {
        let text = self.read(bus, session)?;
        let list = match self {
            Self::Startup => Some(units::read(bus, session, None)?),
            Self::Schedule | Self::Firewall => None,
        };
        Ok(render::view(
            page,
            self,
            session,
            text.as_deref(),
            list.as_ref(),
            writable,
        ))
    }

    pub fn submit(
        self,
        req: &Request,
        bus: &mut impl Call,
        session: &Session,
        writable: bool,
    ) -> Result<Response, Status> {
        if !writable {
            return Err(Status::Forbidden);
        }
        let action = req.posted("action");
        req.action(&session.token, if action == Some("save") { 3 } else { 2 })?;
        let action = action.ok_or(Status::Bad)?;
        if action == "save" {
            let text = req.posted("text").ok_or(Status::Bad)?;
            let rev = req.posted("revision").ok_or(Status::Bad)?;
            return self.write(bus, session, rev, text);
        }
        if self != Self::Startup {
            return Err(Status::Bad);
        }
        let name = req.posted("name").ok_or(Status::Bad)?;
        units::act(bus, session, name, action)?;
        Ok(Response::empty(Status::Ok))
    }

    fn write(
        self,
        bus: &mut impl Call,
        session: &Session,
        rev: &str,
        input: &str,
    ) -> Result<Response, Status> {
        let text = normalize(input)?;
        // Only serializes saves from this CGI. External changes, plugin
        // failures and a write with a lost reply are not atomic operations.
        let _guard = crate::cgi::edit_lock()?;
        if self.revision(self.read(bus, session)?.as_deref()) != rev {
            return Err(Status::Bad);
        }
        session
            .invoke(
                bus,
                "file",
                "write",
                [
                    ("path", string(self.path())),
                    ("data", string(&text)),
                    ("mode", Json::Int(0o644)),
                ],
            )
            .map_err(Status::Ubus)?;
        if self.read(bus, session)?.as_deref() != Some(&text) {
            return Err(Status::Unavailable);
        }
        let revision = self.revision(Some(&text));
        // A service action has its own rpcd authorization. Never retry
        // the successful write if restart/reload fails or times out.
        let reloaded = self.effect().is_none_or(|(unit, action)| {
            let args = [
                ("command", string(format!("/etc/init.d/{unit}"))),
                ("params", Json::Array(vec![string(action)])),
            ];
            session
                .invoke(bus, "file", "exec", args)
                .is_ok_and(|reply| reply.get("code") == Some(&Json::Int(0)))
        });
        Ok(Response::json(
            object([
                ("revision", string(revision)),
                ("text", string(text)),
                ("reloaded", Json::Bool(reloaded)),
            ])
            .to_bytes(),
        ))
    }
}

pub(crate) fn normalize(input: &str) -> Result<String, Status> {
    if input.contains('\0') {
        return Err(Status::Bad);
    }
    // String.trim() in the original JS also trims BOM, but not U+0085.
    let text =
        input.trim_matches(|ch: char| ch == '\u{feff}' || (ch != '\u{85}' && ch.is_whitespace()));
    let mut output = text.replace("\r\n", "\n");
    output.push('\n');
    Ok(output)
}

#[cfg(test)]
mod tests;
