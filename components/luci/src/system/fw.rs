//! Network → Firewall. Only the server knows which sections are legacy
//! redirects. No browser request supplies conversions, ids or field names.
mod legacy;
mod nat;
mod summary;
use super::{
    Call, Json, Page, Request, Response, Session, Status, members, package, rows::Rows, text,
};
use crate::cgi::edit_lock;

const CONFIG: &str = "firewall";
#[derive(Clone, Copy)]
pub enum Screen {
    Translation(nat::Kind),
    Traffic,
    Zones,
}

impl Screen {
    pub fn route(path: &str) -> Option<Self> {
        Some(match path {
            "admin/network/firewall/snats" => Self::Translation(nat::Kind::Source),
            "admin/network/firewall/forwards" => Self::Translation(nat::Kind::Forward),
            "admin/network/firewall/rules" => Self::Traffic,
            "admin/network/firewall/zones" => Self::Zones,
            _ => return None,
        })
    }

    pub fn view(
        self,
        p: &Page,
        bus: &mut impl Call,
        s: &Session,
        writable: bool,
    ) -> Result<String, Status> {
        let rows = Rows::new(package(bus, s, CONFIG)?)?;
        let write = writable && s.has(bus, "uci", CONFIG, "write");
        if legacy::needed(&rows) {
            return Ok(legacy::view(p, &rows, &s.token, write));
        }
        match self {
            Self::Translation(kind) => Ok(kind.view(p, bus, s, &rows, write)),
            Self::Traffic | Self::Zones => Err(Status::Unsupported),
        }
    }

    pub fn submit(
        self,
        req: &Request,
        bus: &mut impl Call,
        s: &Session,
        writable: bool,
    ) -> Result<Response, Status> {
        req.action(&s.token, 2)?;
        if !writable || !s.has(bus, "uci", CONFIG, "write") {
            return Err(Status::Forbidden);
        }
        let _guard = edit_lock()?;
        let rows = Rows::new(package(bus, s, CONFIG)?)?;
        let before = req.posted("before").ok_or(Status::Bad)?;
        if legacy::needed(&rows) {
            if req.posted("migrate") != Some("snat") || before != rows.revision(&["redirect"]) {
                return Err(Status::Bad);
            }
            legacy::stage(bus, s, &rows)?;
        } else {
            match self {
                Self::Translation(kind) => kind.submit(req, bus, s, &rows, before)?,
                _ => return Err(Status::Bad),
            }
        }
        Ok(Response::empty(Status::Ok))
    }
}
