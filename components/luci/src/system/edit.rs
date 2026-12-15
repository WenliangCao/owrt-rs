//! Build the complete edit before the first side effect. Deleting an
//! option, setting an empty string and leaving an option alone differ in UCI.
use super::{
    check::invalid,
    flag, members, rc,
    schema::{Field, Form, Section, Widget},
    text,
};
use crate::{
    bus::{Call, string},
    cgi::Status,
    session::Session,
};
use owrt_ubus::json::Json;

#[derive(Default)]
struct Delta {
    remove: Vec<Json>,
    set: Vec<(String, Json)>,
}
impl Delta {
    fn change(&mut self, key: &str, old: Option<&Json>, value: Option<Json>) {
        if value.as_ref() == old {
            return;
        }
        match value {
            Some(v) => self.set.push((key.to_owned(), v)),
            None => self.remove.push(string(key)),
        }
    }
}

struct Target<'a> {
    config: &'static str,
    section: &'a str,
    delta: Delta,
}
impl<'a> Target<'a> {
    fn new(config: &'static str, section: &'a str) -> Self {
        Self {
            config,
            section,
            delta: Delta::default(),
        }
    }
}

pub(super) struct Plan<'a> {
    core: Target<'a>,
    ntp: Target<'a>,
    ui: Target<'a>,
    enable: bool,
    create: bool,
}

fn valid_value(form: &Form<'_>, f: &Field<'_>, v: &Json) -> bool {
    if let Widget::Servers = f.widget {
        return v.as_array().is_some_and(|items| {
            items.iter().all(|item| {
                item.as_str()
                    .is_some_and(|s| !s.is_empty() && invalid(f.name, s).is_none())
            })
        });
    }
    let Some(s) = v.as_str() else { return false };
    if s.contains('\0') || invalid(f.name, s).is_some() {
        return false;
    }
    match &f.widget {
        Widget::Clock | Widget::Servers => false,
        Widget::Flag(_) => matches!(s, "0" | "1"),
        Widget::Network => s.is_empty() || form.networks().any(|(name, _)| s == name),
        Widget::Choice(list) => {
            list.iter().any(|(value, _)| s == *value) || (list.is_empty() && s.is_empty())
        }
        _ => true,
    }
}

pub(super) fn plan<'a>(form: &Form<'a>, before: &Json, values: &Json) -> Result<Plan<'a>, Status> {
    // Missing fields, extra fields, changing section types and stale edits
    // are not instructions to clear the rest of a previous snapshot.
    let snapshot = form.values();
    if before != &snapshot || members(values).len() != members(&snapshot).len() {
        return Err(Status::Bad);
    }
    let mut plan = Plan {
        core: Target::new("system", form.id),
        ntp: Target::new("system", "ntp"),
        ui: Target::new("luci", "main"),
        enable: flag(&form.data.features, "sysntpd"),
        create: false,
    };
    if plan.enable
        && form
            .section(Section::Ntp)
            .is_some_and(|s| text(s, ".type") != Some("timeserver"))
    {
        return Err(Status::Bad);
    }
    for f in form.fields() {
        if matches!(f.widget, Widget::Clock) {
            continue;
        }
        let key = f.key();
        let v = values.get(f.name).ok_or(Status::Bad)?;
        let previous = before.get(f.name).ok_or(Status::Bad)?;
        let old = form.section(f.section).and_then(|section| section.get(key));
        let delta = match f.section {
            Section::System => &mut plan.core.delta,
            Section::Ntp => &mut plan.ntp.delta,
            Section::Luci => &mut plan.ui.delta,
        };
        if !f.active(values) {
            delta.change(key, old, None);
            continue;
        }
        // Preserve an unrecognised installed selection if no choice was made.
        if previous == v && old.is_some() && matches!(f.widget, Widget::Choice(_) | Widget::Network)
        {
            continue;
        }
        if !valid_value(form, f, v) {
            return Err(Status::Bad);
        }
        if f.name == "enabled" {
            let on = v.as_str() == Some("1");
            plan.create = on && form.section(Section::Ntp).is_none();
            if !on && form.section(Section::Ntp).is_none() {
                continue;
            }
            delta.change(key, old, (!on).then(|| string("0")));
            continue;
        }
        if f.section == Section::Ntp && !plan.create && form.section(Section::Ntp).is_none() {
            continue;
        }
        if f.name == "zonename" {
            let name = v.as_str().ok_or(Status::Bad)?;
            let tz = form.data.zones.get(name).and_then(|z| text(z, "tzstring"));
            delta.change("zonename", old, Some(v.clone()));
            delta.change("timezone", form.system.get("timezone"), tz.map(string));
            continue;
        }
        let remove = match f.widget {
            Widget::Flag(default) => v.as_str() == Some(if default { "1" } else { "0" }),
            Widget::Servers => v.as_array().is_some_and(<[_]>::is_empty),
            _ => v.as_str() == Some(""),
        };
        if f.name == "_mediaurlbase" && matches!(&f.widget,Widget::Choice(list) if list.is_empty())
        {
            continue;
        }
        delta.change(key, old, (!remove).then(|| v.clone()));
    }
    Ok(plan)
}

impl Plan<'_> {
    pub fn stage(self, bus: &mut impl Call, s: &Session) -> Result<(), Status> {
        let mut targets = [self.core, self.ntp, self.ui];
        let delete = targets.iter().any(|t| !t.delta.remove.is_empty());
        let update = targets
            .iter()
            .enumerate()
            .any(|(i, t)| !(i == 1 && self.create) && !t.delta.set.is_empty());
        for (needed, op) in [(delete, "delete"), (self.create, "add"), (update, "set")] {
            if needed && !s.permits(bus, "uci", op) {
                return Err(Status::Forbidden);
            }
        }
        // The daemon's symlink is independent of the UCI enabled flag:
        // even an explicit client-off save enables the service at boot.
        if self.enable {
            rc(bus, s, "enable")?;
        }
        for target in &mut targets {
            if target.delta.remove.is_empty() {
                continue;
            }
            s.invoke(
                bus,
                "uci",
                "delete",
                [
                    ("config", string(target.config)),
                    ("section", string(target.section)),
                    (
                        "options",
                        Json::Array(std::mem::take(&mut target.delta.remove)),
                    ),
                ],
            )
            .map_err(Status::Ubus)?;
        }
        if self.create {
            let answer = s
                .invoke(
                    bus,
                    "uci",
                    "add",
                    [
                        ("config", string("system")),
                        ("type", string("timeserver")),
                        ("name", string("ntp")),
                        (
                            "values",
                            Json::Object(std::mem::take(&mut targets[1].delta.set)),
                        ),
                    ],
                )
                .map_err(Status::Ubus)?;
            if text(&answer, "section") != Some("ntp") {
                return Err(Status::Unavailable);
            }
        }
        for target in targets {
            if target.delta.set.is_empty() {
                continue;
            }
            s.invoke(
                bus,
                "uci",
                "set",
                [
                    ("config", string(target.config)),
                    ("section", string(target.section)),
                    ("values", Json::Object(target.delta.set)),
                ],
            )
            .map_err(Status::Ubus)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        bus::{Rpc, object},
        system::Source,
    };
    use owrt_ubus::json::parse;
    fn config() -> Source {
        Source{
            system:parse(r#"{"core":{".type":"system","hostname":"Atlas","zonename":"UTC","timezone":"GMT0","conloglevel":"8","cronloglevel":"7"},"ntp":{".type":"timeserver","server":["a.example","b.example"]}}"#).unwrap(),
            luci:parse(r#"{"main":{"lang":"auto","mediaurlbase":"/theme"},"languages":{"zh_cn":"Chinese"},"themes":{"Light":"/theme"}}"#).unwrap(),
            features:object([("sysntpd",Json::Bool(true))]),
            zones:parse(r#"{"Europe/Berlin":{"tzstring":"CET-1CEST,M3.5.0,M10.5.0/3"}}"#).unwrap(),
            networks:None,
            daemon:Some(true),
        }
    }
    fn changed(mut values: Json, key: &str, value: Json) -> Json {
        let Json::Object(ref mut fields) = values else {
            panic!()
        };
        fields.iter_mut().find(|(k, _)| k == key).unwrap().1 = value;
        values
    }
    #[test]
    fn untouched_form_materializes_udp_but_does_not_rewrite_utc() {
        let data = config();
        let f = Form::new(&data).unwrap();
        let base = f.values();
        let ops = plan(&f, &base, &base).unwrap();
        assert_eq!(
            ops.core.delta.set,
            vec![("log_proto".into(), string("udp"))]
        );
        assert!(!ops.create && ops.enable && ops.ntp.delta.remove.is_empty());
        assert!(ops.ui.delta.set.is_empty());
    }
    #[test]
    fn disabling_client_is_not_a_service_disable_or_an_empty_list() {
        let data = config();
        let f = Form::new(&data).unwrap();
        let base = f.values();
        let edits = changed(base.clone(), "enabled", string("0"));
        let ops = plan(&f, &base, &edits).unwrap();
        assert!(ops.enable && !ops.create);
        assert_eq!(ops.ntp.delta.remove, vec![string("server")]);
        assert_eq!(ops.ntp.delta.set, vec![("enabled".into(), string("0"))]);
    }
    #[test]
    fn accept_only_installed_choices_and_use_authoritative_timezone() {
        let data = config();
        let f = Form::new(&data).unwrap();
        let base = f.values();
        for (name, bad) in [
            ("zonename", "Moon"),
            ("hostname", "a b"),
            ("notes", "a\0b"),
            ("_lang", "fr"),
            ("_mediaurlbase", "/new"),
            ("log_port", "-1"),
            ("enabled", "2"),
        ] {
            assert!(
                plan(&f, &base, &changed(base.clone(), name, string(bad))).is_err(),
                "{name}"
            );
        }
        let after = changed(base.clone(), "zonename", string("Europe/Berlin"));
        assert!(plan(&f, &after, &base).is_err());
        let ops = plan(&f, &base, &after).unwrap();
        assert_eq!(
            ops.core.delta.set[1],
            ("timezone".into(), string("CET-1CEST,M3.5.0,M10.5.0/3"))
        );
        assert!(plan(&f, &base, &Json::Object(vec![])).is_err());
        let bad = changed(
            base.clone(),
            "server",
            Json::Array(vec![string("bad domain")]),
        );
        assert!(plan(&f, &base, &bad).is_err());
    }

    #[derive(Default)]
    struct Recorder {
        denied: &'static str,
        fail: &'static str,
        steps: Vec<String>,
    }
    impl Call for Recorder {
        fn call(&mut self, obj: &str, method: &str, args: Json) -> Rpc<Json> {
            assert_eq!(text(&args, "ubus_rpc_session"), Some("session"));
            if obj == "session" {
                return Ok(object([(
                    "access",
                    Json::Bool(text(&args, "function") != Some(self.denied)),
                )]));
            }
            self.steps.push(format!("{obj}.{method}"));
            if self.fail == method {
                return Err(9);
            }
            if method == "init" {
                assert_eq!(text(&args, "action"), Some("enable"))
            }
            if method == "add" {
                return Ok(object([("section", string("ntp"))]));
            }
            Ok(Json::Null)
        }
    }
    #[test]
    fn preflight_before_service_and_no_mutation_after_failed_delete() {
        let data = config();
        let f = Form::new(&data).unwrap();
        let base = f.values();
        let values = changed(base.clone(), "enabled", string("0"));
        let session = Session {
            id: "session".into(),
            token: "token".into(),
            acl: Json::Null,
        };
        for deny in ["set", "delete", "init"] {
            let mut b = Recorder {
                denied: deny,
                ..Default::default()
            };
            assert!(
                plan(&f, &base, &values)
                    .unwrap()
                    .stage(&mut b, &session)
                    .is_err()
            );
            assert!(b.steps.is_empty());
        }
        let mut b = Recorder {
            fail: "delete",
            ..Default::default()
        };
        assert_eq!(
            plan(&f, &base, &values).unwrap().stage(&mut b, &session),
            Err(Status::Ubus(9))
        );
        assert_eq!(b.steps, ["rc.init", "uci.delete"]);
    }
    #[test]
    fn missing_ntp_becomes_one_named_add_before_setting_the_core() {
        let mut data = config();
        if let Json::Object(ref mut entries) = data.system {
            entries.retain(|(k, _)| k != "ntp");
        }
        let f = Form::new(&data).unwrap();
        let base = f.values();
        let values = changed(base.clone(), "enabled", string("1"));
        let values = changed(values, "server", Json::Array(vec![string("clock.test")]));
        let ops = plan(&f, &base, &values).unwrap();
        assert!(ops.create);
        let mut b = Recorder::default();
        let session = Session {
            id: "session".into(),
            token: "token".into(),
            acl: Json::Null,
        };
        ops.stage(&mut b, &session).unwrap();
        assert_eq!(b.steps, ["rc.init", "uci.add", "uci.set"]);
    }
}
