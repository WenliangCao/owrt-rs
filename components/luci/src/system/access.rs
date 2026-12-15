//! Management access is two projections of existing UCI packages, not
//! a browser-supplied UCI address. Anonymous sections keep their real ID
//! across a save; only rpcd can allocate a new one.
mod fields;
mod render;
#[cfg(test)]
mod tests;

use super::Bindings;
use super::{input, members, package, patch::Target, text};
use crate::{
    bus::{Call, string},
    cgi::{Request, Response, Status},
    page::Page,
    session::Session,
};
use fields::Field;
use owrt_ubus::json::Json;

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Access {
    Web,
    Ssh,
}

impl Access {
    pub fn route(path: &str) -> Option<Self> {
        match path {
            "admin/system/admin/uhttpd" => Some(Self::Web),
            "admin/system/admin/dropbear" => Some(Self::Ssh),
            _ => None,
        }
    }
    fn config(self) -> &'static str {
        match self {
            Self::Web => "uhttpd",
            Self::Ssh => "dropbear",
        }
    }
    fn fields(self) -> &'static [Field] {
        match self {
            Self::Web => fields::WEB,
            Self::Ssh => fields::SSH,
        }
    }
    fn writable(self, bus: &mut impl Call, session: &Session, writable: bool) -> bool {
        writable && session.has(bus, "uci", self.config(), "write")
    }
    fn read(self, bus: &mut impl Call, s: &Session) -> Result<Form, Status> {
        let data = package(bus, s, self.config())?;
        let networks = (self == Self::Ssh).then(|| Bindings::read(bus, s));
        Form::new(self, data, networks)
    }
    pub fn view(
        self,
        page: &Page<'_>,
        bus: &mut impl Call,
        s: &Session,
        writable: bool,
    ) -> Result<String, Status> {
        let form = self.read(bus, s)?;
        Ok(render::view(
            page,
            &form,
            &s.token,
            self.writable(bus, s, writable),
        ))
    }
    pub fn submit(
        self,
        req: &Request,
        bus: &mut impl Call,
        s: &Session,
        writable: bool,
    ) -> Result<Response, Status> {
        if req.posted("token") != Some(s.token.as_str()) || !self.writable(bus, s, writable) {
            return Err(Status::Forbidden);
        }
        let action = match (self, req.posted("action"), req.posted("section")) {
            (_, Some("save"), None) => Action::Save,
            (Self::Ssh, Some("add"), None) => Action::Add,
            (Self::Ssh, Some("remove"), Some(id)) => Action::Remove(id),
            _ => return Err(Status::Bad),
        };
        let before = input(req, "before")?;
        let values = input(req, "values")?;
        let _guard = crate::cgi::edit_lock()?;
        let form = self.read(bus, s)?;
        form.plan(action, &before, &values)?.stage(bus, s)?;
        Ok(Response::empty(Status::Ok))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action<'a> {
    Save,
    Add,
    Remove(&'a str),
}

struct Form {
    access: Access,
    rows: Vec<(String, Json)>,
    networks: Option<Bindings>,
}
impl Form {
    fn new(access: Access, data: Json, networks: Option<Bindings>) -> Result<Self, Status> {
        let Json::Object(mut rows) = data else {
            return Err(Status::Unavailable);
        };
        rows.retain(|(id, row)| {
            text(row, ".type") == Some(access.config()) && (access == Access::Ssh || id == "main")
        });
        if access == Access::Web && rows.len() != 1 {
            return Err(Status::NotFound);
        }
        for (id, row) in &rows {
            if id.is_empty()
                || !id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
                || text(row, ".name") != Some(id)
                || access
                    .fields()
                    .iter()
                    .any(|f| row.get(f.name).is_some_and(|v| v.as_str().is_none()))
            {
                return Err(Status::Unavailable);
            }
        }
        Ok(Self {
            access,
            rows,
            networks,
        })
    }

    // Bind only the editable projection. Keep missing options distinct from
    // explicit defaults, and do not serialize certificates or unrelated fields.
    fn baseline(&self) -> Json {
        Json::Array(
            self.rows
                .iter()
                .map(|(id, row)| {
                    let mut keys = vec![("id".into(), string(id))];
                    keys.extend(
                        self.access
                            .fields()
                            .iter()
                            .filter_map(|f| row.get(f.name).map(|v| (f.name.into(), v.clone()))),
                    );
                    Json::Object(keys)
                })
                .collect(),
        )
    }

    fn plan<'a>(
        &'a self,
        action: Action<'a>,
        before: &Json,
        values: &Json,
    ) -> Result<Plan<'a>, Status> {
        if self.access == Access::Web && action != Action::Save {
            return Err(Status::Bad);
        }
        let inputs = values.as_array().ok_or(Status::Bad)?;
        if inputs.len() != self.rows.len() || before != &self.baseline() {
            return Err(Status::Bad);
        }
        let mut targets = Vec::new();
        let fields = self.access.fields();
        for ((id, row), input) in self.rows.iter().zip(inputs) {
            if members(input).len() != fields.len() + 1 || text(input, "id") != Some(id) {
                return Err(Status::Bad);
            }
            if action == Action::Remove(id) {
                continue;
            }
            let mut target = Target::new(self.access.config(), id);
            for field in fields {
                let next = field.parse(row, input, self.networks.as_ref())?;
                target.delta.change(field.name, row.get(field.name), next);
            }
            targets.push(target);
        }
        if matches!(action, Action::Remove(_)) && targets.len() == self.rows.len() {
            return Err(Status::Bad);
        }
        Ok(Plan { action, targets })
    }
}

struct Plan<'a> {
    action: Action<'a>,
    targets: Vec<Target<'a>>,
}
impl Plan<'_> {
    fn stage(mut self, bus: &mut impl Call, s: &Session) -> Result<(), Status> {
        let delete = matches!(self.action, Action::Remove(_))
            || self.targets.iter().any(|t| !t.delta.remove.is_empty());
        let update = self.targets.iter().any(|t| !t.delta.set.is_empty());
        for (needed, method) in [
            (delete, "delete"),
            (self.action == Action::Add, "add"),
            (update, "set"),
        ] {
            if needed && !s.permits(bus, "uci", method) {
                return Err(Status::Forbidden);
            }
        }
        // All rows were validated before the first call. A partial RPC
        // failure remains in this session's journal, never retried or applied.
        if let Action::Remove(id) = self.action {
            s.invoke(
                bus,
                "uci",
                "delete",
                [("config", string("dropbear")), ("section", string(id))],
            )
            .map_err(Status::Ubus)?;
        }
        for t in &mut self.targets {
            t.delete_options(bus, s)?;
        }
        if self.action == Action::Add {
            let answer = s
                .invoke(
                    bus,
                    "uci",
                    "add",
                    [
                        ("config", string("dropbear")),
                        ("type", string("dropbear")),
                        ("values", Json::Object(Vec::new())),
                    ],
                )
                .map_err(Status::Ubus)?;
            if text(&answer, "section").is_none_or(str::is_empty) {
                return Err(Status::Unavailable);
            }
        }
        for t in self.targets {
            t.update(bus, s)?;
        }
        Ok(())
    }
}
