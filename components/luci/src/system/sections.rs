//! Each editor is a closed projection of one UCI package. The browser
//! selects neither sections nor option names. Only SSH allocates new IDs.
mod fields;
mod render;
#[cfg(test)]
mod tests;

use super::Bindings;
use super::{
    input, members, package,
    patch::Target,
    rows::{Journal, Rows},
    text,
};
use crate::{
    bus::{Call, string},
    cgi::{Request, Response, Status},
    page::Page,
    session::Session,
};
use fields::Field;
use owrt_ubus::json::Json;

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Editor {
    Web,
    Ssh,
    Upgrade,
}
struct Section {
    kind: &'static str,
    title: &'static str,
    fields: &'static [Field],
}

impl Editor {
    pub fn route(path: &str) -> Option<Self> {
        match path {
            "admin/system/admin/uhttpd" => Some(Self::Web),
            "admin/system/admin/dropbear" => Some(Self::Ssh),
            "admin/system/attendedsysupgrade/configuration" => Some(Self::Upgrade),
            _ => None,
        }
    }
    fn config(self) -> &'static str {
        match self {
            Self::Web => "uhttpd",
            Self::Ssh => "dropbear",
            Self::Upgrade => "attendedsysupgrade",
        }
    }
    fn sections(self) -> &'static [Section] {
        match self {
            Self::Web => &[Section {
                kind: "uhttpd",
                title: "Settings",
                fields: fields::WEB,
            }],
            Self::Ssh => &[Section {
                kind: "dropbear",
                title: "Dropbear Instance",
                fields: fields::SSH,
            }],
            Self::Upgrade => &[
                Section {
                    kind: "server",
                    title: "Server",
                    fields: fields::SERVER,
                },
                Section {
                    kind: "client",
                    title: "Client",
                    fields: fields::CLIENT,
                },
            ],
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
        req.action(
            &s.token,
            3 + usize::from(matches!(action, Action::Remove(_))),
        )?;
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
    editor: Editor,
    rows: Rows,
    networks: Option<Bindings>,
}
impl Form {
    fn new(editor: Editor, data: Json, networks: Option<Bindings>) -> Result<Self, Status> {
        let form = Self {
            editor,
            rows: Rows::new(data)?,
            networks,
        };
        if editor == Editor::Web && form.visible().count() != 1 {
            return Err(Status::NotFound);
        }
        for (section, _, row) in form.visible() {
            for f in section.fields {
                if row.get(f.name).is_some_and(|raw| !f.accepts(raw)) {
                    return Err(Status::Unavailable);
                }
            }
        }
        Ok(form)
    }

    fn group(&self, section: &'static Section) -> impl Iterator<Item = (&str, &Json)> {
        self.rows.iter().filter(move |(id, row)| {
            text(row, ".type") == Some(section.kind)
                && (self.editor != Editor::Web || *id == "main")
        })
    }

    // TypedSection groups rows in page order, retaining UCI order within
    // each group. Use this one projection for rendering, snapshots and writes.
    fn visible(&self) -> impl Iterator<Item = (&'static Section, &str, &Json)> {
        self.editor
            .sections()
            .iter()
            .flat_map(|section| self.group(section).map(move |(id, row)| (section, id, row)))
    }

    fn baseline(&self) -> Json {
        Json::Array(
            self.visible()
                .map(|(section, id, row)| {
                    let mut keys = vec![
                        ("id".into(), string(id)),
                        ("type".into(), string(section.kind)),
                    ];
                    keys.extend(
                        section
                            .fields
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
    ) -> Result<Journal<'a>, Status> {
        if self.editor != Editor::Ssh && action != Action::Save {
            return Err(Status::Bad);
        }
        let mut inputs = values.as_array().ok_or(Status::Bad)?.iter();
        if before != &self.baseline() {
            return Err(Status::Bad);
        }
        let config = self.editor.config();
        let mut journal = Journal::new(config, Vec::new());
        for (section, id, row) in self.visible() {
            let input = inputs.next().ok_or(Status::Bad)?;
            if members(input).len() != section.fields.len() + 1 || text(input, "id") != Some(id) {
                return Err(Status::Bad);
            }
            if action == Action::Remove(id) {
                journal.remove = Some(id);
                continue;
            }
            let mut target = Target::new(config, id);
            for field in section.fields {
                let next = field.parse(row, input, self.networks.as_ref())?;
                target.delta.change(field.name, row.get(field.name), next);
            }
            journal.updates.push(target);
        }
        if inputs.next().is_some()
            || matches!(action, Action::Remove(_)) && journal.remove.is_none()
        {
            return Err(Status::Bad);
        }
        if action == Action::Add {
            journal.add.push(("dropbear", Json::Object(Vec::new())));
        }
        Ok(journal)
    }
}
