use super::{
    App, Download, JSON, JsCast, JsValue, Object, Phase, Reflect, Result, Value, changes, child,
    escape, model, put, window,
};
use std::fmt::Write as _;

fn pretty(value: &JsValue) -> Result<String> {
    JSON::stringify_with_replacer_and_space(value, &JsValue::NULL, &4.into())?
        .as_string()
        .ok_or(JsValue::NULL)
}

fn field(name: &str, index: u8, label: &str, control: &str) -> String {
    format!(
        r#"<div class="cbi-value" id="cbi-json-request-{name}" data-index="{index}" data-field="cbid.json.request.{name}" data-name="{name}"><label class="cbi-value-title" for="widget.cbid.json.request.{name}">{label}</label><div class="cbi-value-field">{control}</div></div>"#
    )
}

impl App {
    fn dialog(&self, title: &str, html: &str) -> Result {
        self.overlay.set_attribute("data-busy", "")?;
        self.panel.set_attribute("aria-label", &self.label(title))?;
        self.panel
            .set_inner_html(&format!("<h4>{}</h4>{html}", self.t(title)));
        if self.panel.parent_element().is_none() {
            self.overlay.append_child(&self.panel)?;
        }
        changes::present(&self.overlay, ".modal.attended")
    }

    fn close_button(&self) -> String {
        format!(
            r#"<div class="right"><button type="button" class="btn" data-asu="close">{}</button></div>"#,
            self.t("close")
        )
    }

    fn controls(&self, what: &str, disabled: bool) -> String {
        let disabled = if disabled { " disabled" } else { "" };
        format!(
            r#"<div class="right"><button type="button" class="btn" data-asu="close">{}</button> <button class="btn cbi-button cbi-button-positive important" data-asu="{what}"{disabled}>{}</button></div>"#,
            self.t("cancel"),
            self.t(what)
        )
    }

    pub(super) fn busy(&self, title: &str, detail: &str) -> Result {
        self.dialog(
            title,
            &format!(r#"<p class="asu-wait" role="status">{detail}</p>"#),
        )
    }

    pub(super) fn message(&self, title: &str, detail: &str) -> Result {
        self.phase.replace(Phase::Message);
        let mut html = self.close_button();
        if !detail.is_empty() && detail != self.t(title) {
            html.insert_str(0, &format!("<p>{detail}</p>"));
        }
        self.dialog(title, &html)
    }

    pub(super) fn connection(&self, url: &str, error: &str) -> Result {
        self.phase.replace(Phase::Message);
        let detail = if error.trim().is_empty() {
            String::new()
        } else {
            format!("<pre>{}</pre>", escape(error))
        };
        self.dialog(
            "connection",
            &format!(
                "<p>{}</p>{detail}{}",
                self.t("unreachable").replace("%s", &escape(url)),
                self.close_button()
            ),
        )
    }

    pub(super) fn choose(&self, options: Vec<model::Candidate>) -> Result {
        let mut select = String::from(
            r#"<div id="cbid.json.request.version"><select id="widget.cbid.json.request.version" class="cbi-input-select">"#,
        );
        for (i, option) in options.iter().enumerate() {
            let value = escape(&option.version);
            let mut title = value.clone();
            if let Some(rev) = &option.revision {
                let _ = write!(title, " - {}", escape(rev));
            }
            if option.installed {
                title = self.t("installed").replace("%s", &title);
            }
            let selected = if i == 0 { " selected" } else { "" };
            let _ = write!(
                select,
                r#"<option value="{value}"{selected}>{title}</option>"#
            );
        }
        select.push_str("</select></div>");
        let mut fields = field("version", 0, &self.t("select"), &select);
        if self.advanced() {
            let profile = self.firmware.get("profile").text();
            let input = format!(
                r#"<div id="cbid.json.request.profile"><input id="widget.cbid.json.request.profile" type="text" class="cbi-input-text" value="{profile}"></div>"#
            );
            fields.push_str(&field("profile", 1, &self.t("board"), &input));
            let mut list =
                String::from(r#"<div id="cbid.json.request.packages" class="cbi-dynlist">"#);
            for name in self.package_names()? {
                let value = escape(&name);
                let _ = write!(
                    list,
                    r#"<div class="item" tabindex="0" draggable="true"><span>{value}</span><input type="hidden" value="{value}"></div>"#
                );
            }
            list.push_str(r#"<div class="add-item control-group"><input id="widget.cbid.json.request.packages" type="text" class="cbi-input-text"><div class="btn cbi-button cbi-button-add">+</div></div></div>"#);
            fields.push_str(&field("packages", 2, &self.t("packages"), &list));
        }
        self.phase.replace(Phase::Selection(options));
        self.dialog("available",&format!(r#"<p>{}</p><div id="cbi-json" class="cbi-map"><div class="cbi-section"><div class="cbi-section-descr">{}</div><div id="cbi-json-request" class="cbi-section-node" data-section-id="request">{fields}</div></div></div>{}"#,self.current("current"),self.t("defaults"),self.controls("request",false)))
    }

    pub(super) fn complete(
        &self,
        meta: &Value,
        name: &str,
        file: &Download,
        mirrors: &[String],
    ) -> Result {
        self.dialog("built",&format!(r#"<div class="table"></div><p class="mt-2"><label class="btn"><input type="checkbox" checked></label></p>{}"#,self.controls("install",!self.view.has_attribute("data-install"))))?;
        let doc = self.panel.owner_document().ok_or(JsValue::NULL)?;
        child(&self.panel, ".mt-2 label")?.append_with_str_2(" ", &self.label("keep"))?;
        let table = child(&self.panel, ".table")?;
        let row = |title: &str, html: &str| -> Result {
            // LuCI puts tr directly inside a div, not an HTML table.
            let tr = doc.create_element("tr")?;
            tr.set_class_name("tr");
            let label = if title.is_empty() {
                String::new()
            } else {
                self.t(title)
            };
            tr.set_inner_html(&format!(
                r#"<td class="td left" width="33%">{label}</td><td class="td left">{html}</td>"#
            ));
            table.append_child(&tr)?;
            Ok(())
        };
        row(
            "version",
            &format!(
                "{} {}",
                meta.get("version_number").text(),
                meta.get("version_code").text()
            ),
        )?;
        row("sha", &escape(&file.sha))?;
        if self.advanced() {
            row("profile", &meta.get("id").text())?;
            row("target", &meta.get("target").text())?;
            row("build-date", &meta.get("build_at").text())?;
            row("filename", &escape(name))?;
            row("filesystem", &self.firmware.get("filesystem").text())?;
        }
        row(
            "",
            &format!(
                r#"<a rel="noreferrer" href="{}">{}</a>"#,
                escape(&file.url),
                self.t("download-file")
            ),
        )?;
        if !mirrors.is_empty() {
            let mut items = String::from(r#"<div id="rebuilder_status">"#);
            for (i, s) in mirrors.iter().enumerate() {
                let _ = write!(items, r#"<p data-mirror="{i}">⏳ {}</p>"#, escape(s));
            }
            items.push_str("</div>");
            row("rebuilds", &items)?;
        }
        Ok(())
    }

    pub(super) fn mirror_status(&self, index: usize, label: &str, url: Option<&str>) -> Result {
        let item = child(&self.panel, &format!(r#"[data-mirror="{index}"]"#))?;
        if let Some(url) = url {
            item.set_inner_html(&format!(
                r#"{} (<a rel="noreferrer" href="{}">{}</a>)"#,
                escape(label),
                escape(url),
                self.t("download")
            ));
        } else {
            item.set_text_content(Some(label));
        }
        Ok(())
    }

    fn support(&self) -> String {
        format!(
            r#"<a rel="noreferrer" href="https://forum.openwrt.org/t/luci-attended-sysupgrade-support-thread/230552">{}</a>"#,
            self.t("thread")
        )
    }

    pub(super) fn diagnostic(&self, error: &Value, ticket: Option<&str>) -> Result {
        // Never serialize App or the view. Only the fields in the public
        // ASU diagnostic, and only after an explicit Copy action.
        let request = Object::assign(
            &Object::new(),
            self.data.0.dyn_ref::<Object>().ok_or(JsValue::NULL)?,
        );
        if let Some(ticket) = ticket {
            put(&request, "request_hash", &ticket.into())?;
        }
        put(&request, "sha256_unsigned", &"".into())?;
        Object::assign(
            &request,
            self.firmware.0.dyn_ref::<Object>().ok_or(JsValue::NULL)?,
        );
        let data = pretty(&request)?;
        let detail = error.get("detail");
        let message = if let Some(s) = detail.0.as_string() {
            s
        } else if detail.present() {
            pretty(&detail.0)?
        } else {
            String::new()
        };
        let mut html = format!(
            r#"<p>{}{}</p><button class="btn cbi-button cbi-button-positive important" data-asu="copy">{}</button><p>{}</p><p>{}</p><pre tabindex="0">{}</pre>"#,
            self.support(),
            self.t("after"),
            self.t("copy"),
            self.t("response").replace("%s", &escape(&message)),
            self.t("request-data"),
            escape(&data)
        );
        let mut report = format!("Server response: {message}\n\n");
        let fence = "\x60\x60\x60";
        for (title, content) in [
            ("Request Data", data),
            ("STDOUT", error.get("stdout").raw()),
            ("STDERR", error.get("stderr").raw()),
        ] {
            if content.is_empty() {
                continue;
            }
            let _ = writeln!(
                report,
                "[details=\"{title}\"]\n{fence}\n{content}\n{fence}\n[/details]"
            );
            if title != "Request Data" {
                let _ = write!(
                    html,
                    r#"<b>{title}:</b><pre tabindex="0">{}</pre>"#,
                    escape(&content)
                );
            }
        }
        html.push_str(&self.close_button());
        self.phase.replace(Phase::Diagnostic(report));
        self.dialog("error", &html)?;
        // Keep the separator distinct from the translated text run.
        child(&self.panel, "p")?.prepend_with_str_2(&self.label("first"), " ")
    }

    pub(super) async fn copy(&self, report: &str) -> Result {
        let nav = window()?.navigator();
        let clipboard =
            Reflect::get(&nav, &"clipboard".into())?.dyn_into::<web_sys::Clipboard>()?;
        clipboard.write_text(report).await?;
        self.message(
            "copied",
            &format!("{} {}.", self.t("paste"), self.support()),
        )
    }

    pub(super) fn installing(&self) -> Result {
        self.dialog(
            "installing",
            &format!(
                r#"<div class="spinning"><p>{}</p><p>{} {}</p><b>{}</b></div>"#,
                self.t("installing-info"),
                self.t("reboot"),
                self.t("wait"),
                self.t("warning")
            ),
        )
    }
}
