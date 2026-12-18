use super::*;
use crate::{amount::bytes, request, transfer};
use std::fmt::Write as _;
use web_sys::HtmlTextAreaElement;

impl App {
    fn program(&self) -> &'static str {
        if self.apk { "apk" } else { "opkg" }
    }
    fn checked(&self, name: &str) -> bool {
        child(&self.panel, &format!("input[name={name}]"))
            .ok()
            .and_then(|node| node.dyn_into::<HtmlInputElement>().ok())
            .is_some_and(|i| i.checked())
    }
    pub(super) fn dialog(self: &Rc<Self>, node: &Element) -> Result {
        if node.has_attribute("disabled") {
            return Ok(());
        }
        let action = attr(node, "data-ui")?;
        if action == "browse" {
            child(&self.panel, "input[type=file]")?
                .dyn_into::<HtmlInputElement>()?
                .click();
            return Ok(());
        }
        let phase = self.phase.replace(Phase::Busy);
        match (phase, action.as_str()) {
            (Phase::Result(ticket), "dismiss") => self.cleanup(ticket, true),
            (Phase::Review(ticket), "cancel") => self.cleanup(Some(ticket), false),
            (_, "cancel") => self.close(),
            (Phase::Detail { verb, name, extra }, "accept") if self.writable => {
                let langs = Array::new();
                if self.checked("i18ninstall") {
                    for item in extra {
                        langs.push(&item.into());
                    }
                }
                self.install(verb, name, self.checked("overwrite"), langs)
            }
            (Phase::Manual(name), "accept") if self.writable => {
                self.input("install")?.set_value("");
                self.install("install", name, false, Array::new())
            }
            (Phase::Remove(name), "accept") if self.writable => self.execute(
                "remove",
                Array::of3(
                    &"remove".into(),
                    &name.into(),
                    &self.checked("autoremove").into(),
                ),
                None,
            ),
            (Phase::Config(version), "save") if self.writable => self.save(version),
            (Phase::Picking, "upload") if self.writable => self.upload(),
            (Phase::Review(ticket), "accept") if self.writable => self.execute(
                "install",
                Array::of2(&"confirm".into(), &ticket.clone().into()),
                Some(ticket),
            ),
            (old, _) => {
                self.phase.replace(old);
                Ok(())
            }
        }
    }
    fn install(
        self: &Rc<Self>,
        verb: &'static str,
        name: String,
        overwrite: bool,
        langs: Array,
    ) -> Result {
        self.execute(
            verb,
            Array::of4(&verb.into(), &name.into(), &overwrite.into(), &langs),
            None,
        )
    }
    pub(super) fn execute(
        self: &Rc<Self>,
        verb: &'static str,
        cmd: Array,
        ticket: Option<String>,
    ) -> Result {
        let html = format!(
            r#"<h4>{}</h4><p class="spinning">{}</p>"#,
            self.t("executing"),
            self.rich("waiting", &[self.program(), verb])
        );
        self.open(&html, Phase::Busy)?;
        let app = self.clone();
        spawn_local(async move {
            let result = app
                .request(&cmd)
                .await
                .and_then(|data| app.report(verb, &data, ticket));
            if result.is_err() {
                app.failed();
            }
        });
        Ok(())
    }
    fn report(&self, verb: &str, data: &Value, ticket: Option<String>) -> Result {
        let code = data.get("code").0.as_f64().ok_or(JsValue::NULL)? as i32;
        let mut html = format!("<h4>{}</h4>", self.t("executing"));
        for k in ["pkmcmd", "stdout", "stderr"] {
            let Some(value) = data.get(k).0.as_string().filter(|v| !v.is_empty()) else {
                continue;
            };
            if k == "stderr" {
                let _ = write!(
                    html,
                    r#"<h5>{}</h5><pre class="errors">{}</pre>"#,
                    self.t("errors"),
                    escape(&value)
                );
            } else {
                let _ = write!(html, "<pre>{}</pre>", escape(&value));
            }
        }
        if code != 0 {
            let visible = match code & 255 {
                0 => -1,
                n => n,
            };
            let _ = write!(
                html,
                "<p>{}</p>",
                self.rich("failed", &[self.program(), verb, &visible.to_string()])
            );
        }
        let _ = write!(
            html,
            r#"<div class="button-row"><div class="btn" data-ui="dismiss">{}</div></div>"#,
            self.t("dismiss")
        );
        self.open(&html, Phase::Result(ticket))
    }
    fn cleanup(self: &Rc<Self>, ticket: Option<String>, reload: bool) -> Result {
        if let Some(ticket) = ticket {
            let app = self.clone();
            self.panel
                .set_inner_html(&format!(r#"<p class="spinning">{}</p>"#, self.t("loading")));
            spawn_local(async move {
                let cmd = Array::of2(&"cancel".into(), &ticket.into());
                if app.request(&cmd).await.is_err() {
                    app.failed();
                    return;
                }
                let _ = app.close();
                if reload {
                    let _ = app.refresh();
                }
            });
            return Ok(());
        }
        self.close()?;
        if reload {
            self.refresh()?;
        }
        Ok(())
    }
    fn prompt(&self, name: &str, facts: &str, ticket: Option<String>) -> Result {
        let message = if ticket.is_some() || name.contains('/') {
            "warning"
        } else if self
            .data
            .borrow()
            .available
            .providers(name)
            .next()
            .is_none()
        {
            "notFound"
        } else {
            "attempt"
        };
        let mut html = format!(
            r#"<h4>{}</h4><p>{}</p>{facts}<div class="right"><div class="btn cbi-button-neutral" data-ui="cancel">{}</div> "#,
            self.t("manual"),
            self.rich(message, &[&escape(name)]),
            self.t("cancel")
        );
        if message != "notFound" {
            let target = if ticket.is_some() {
                if self.apk {
                    "/tmp/upload.apk"
                } else {
                    "/tmp/upload.ipk"
                }
            } else {
                name
            };
            let _ = write!(
                html,
                r#"<div class="btn cbi-button-action" data-command="install" data-package="{}" data-ui="accept">{}</div>"#,
                escape(target),
                self.t("add")
            );
        }
        html.push_str("</div>");
        self.open(
            &html,
            match ticket {
                Some(t) => Phase::Review(t),
                None => Phase::Manual(name.to_owned()),
            },
        )
    }
    pub(super) fn manual(&self) -> Result {
        let name = self.input("install")?.value();
        if name.is_empty() {
            return Ok(());
        }
        self.prompt(&name, "", None)
    }
    fn config_title(&self) -> String {
        self.rich("configuration", &[&self.program().to_ascii_uppercase()])
    }
    pub(super) fn configure(self: &Rc<Self>) -> Result {
        self.open(
            &format!(
                r#"<h4>{}</h4><p class="spinning">{}</p>"#,
                self.config_title(),
                self.t("retrieve")
            ),
            Phase::Busy,
        )?;
        let app = self.clone();
        spawn_local(async move {
            let cmd = Array::of1(&"config".into());
            if app
                .request(&cmd)
                .await
                .and_then(|d| app.config(&d))
                .is_err()
            {
                app.failed();
            }
        });
        Ok(())
    }
    fn config(&self, data: &Value) -> Result {
        let mut html = format!(
            "<h4>{}</h4><p>{}</p>",
            self.config_title(),
            self.rich(if self.apk { "apkConfig" } else { "opkgConfig" }, &[])
        );
        let mut contents = Vec::new();
        for item in data.get("files").items() {
            let (name, value) = item.pair().ok_or(JsValue::NULL)?;
            let path = name.text();
            let text = value.0.as_string().ok_or(JsValue::NULL)?;
            let height = text.matches('\n').count().clamp(3, 10);
            let _ = write!(
                html,
                r#"<h5>{path}</h5><textarea name="{path}" rows="{height}"></textarea>"#
            );
            contents.push(text);
        }
        let _ = write!(
            html,
            r#"<div class="button-row"><div class="btn cbi-button-neutral" data-ui="cancel">{}</div> <div class="btn cbi-button-positive" data-ui="save"{}>{}</div></div>"#,
            self.t("cancel"),
            self.disabled(),
            self.t("save")
        );
        self.open(&html, Phase::Config(string(data, "version")?))?;
        let fields = self.panel.query_selector_all("textarea")?;
        for (i, text) in contents.iter().enumerate() {
            fields
                .get(i as u32)
                .ok_or(JsValue::NULL)?
                .dyn_into::<HtmlTextAreaElement>()?
                .set_value(text);
        }
        Ok(())
    }
    fn save(self: &Rc<Self>, version: String) -> Result {
        let fields = self.panel.query_selector_all("textarea")?;
        let values = Array::new();
        for i in 0..fields.length() {
            let area = fields
                .get(i)
                .ok_or(JsValue::NULL)?
                .dyn_into::<HtmlTextAreaElement>()?;
            values.push(&area.value().into());
        }
        self.open(
            &format!(
                r#"<h4>{}</h4><p class="spinning">{}</p>"#,
                self.config_title(),
                self.t("saving")
            ),
            Phase::Busy,
        )?;
        let app = self.clone();
        spawn_local(async move {
            let cmd = Array::of3(&"save".into(), &version.into(), &values);
            if app.request(&cmd).await.is_err() {
                app.failed();
            } else {
                let _ = app.close();
            }
        });
        Ok(())
    }
    pub(super) fn browse(&self) -> Result {
        self.open(&format!(r#"<h4>{}</h4><p>{}</p><div style="display:flex"><div class="left" style="flex:1"><input type="file" style="display:none"><button class="btn cbi-button" data-ui="browse">{}</button></div><div class="right" style="flex:1"><button class="btn" data-ui="cancel">{}</button> <button class="btn cbi-button-action important" data-ui="upload" disabled>{}</button></div></div>"#,self.t("uploading"),self.t("select"),self.t("browse"),self.t("cancel"),self.t("upload")),Phase::Picking)
    }
    pub(super) fn selected(&self) -> Result {
        transfer::selected(&self.panel, &self.label("name"), &self.label("size"))
    }
    fn upload(self: &Rc<Self>) -> Result {
        let file = transfer::file(&self.panel)?;
        let name = file.name();
        let size = bytes(file.size() as i64);
        let prefix = format!("P{}", attr(&self.view, "data-token")?);
        let payload = transfer::body(prefix, &file)?;
        self.open(&format!(r#"<h4>{}</h4><div class="cbi-progressbar" title="0%"><div style="width:0"></div></div>"#,self.t("uploading")),Phase::Busy)?;
        let app = self.clone();
        let bar = child(&self.panel, ".cbi-progressbar")?;
        request(
            PATH,
            0,
            move |status, body| {
                let reply = || -> Result {
                    if status != 200 {
                        return Err(JsValue::NULL);
                    }
                    let value = Value(JSON::parse(&body)?);
                    let details = format!(
                        "<ul><li>{}: {size}</li><li>{}: {}</li><li>{}: {}</li></ul>",
                        app.t("size"),
                        app.t("md5"),
                        value.get("md5").text(),
                        app.t("sha256"),
                        value.get("sha256").text()
                    );
                    app.prompt(&name, &details, Some(string(&value, "ticket")?))
                };
                if reply().is_err() {
                    app.failed();
                }
            },
            |xhr| {
                transfer::meter(xhr, bar, |_| {})?;
                xhr.send_with_opt_blob(Some(&payload))
            },
        )
    }
}
