use super::super::render::{actions, dynlist, messages, network};
use super::{
    Editor, Form, Json,
    fields::{Field, Kind},
    text,
};
use crate::page::{Page, escape};
use std::fmt::Write as _;

pub(super) use super::super::render::description;

struct Render<'a> {
    page: &'a Page<'a>,
    form: &'a Form,
    disabled: &'static str,
}

impl Render<'_> {
    fn field(&self, out: &mut String, id: &str, row: &Json, index: usize, field: &Field) {
        let page = self.page;
        let name = field.name;
        let config = self.form.editor.config();
        let disabled = self.disabled;
        let hidden = if field.active(row) { "" } else { " hidden" };
        let key = format!("cbid.{config}.{id}.{name}");
        let _ = write!(
            out,
            r#"<div class="cbi-value{hidden}" id="cbi-{config}-{id}-{name}" data-index="{index}" data-field="{key}" data-name="{name}"><label class="cbi-value-title" for="widget.{key}">{}</label><div class="cbi-value-field">"#,
            page.t(field.title)
        );
        let raw = text(row, name);
        match field.kind {
            Kind::Flag { on, default, .. } => {
                let checked = if raw.map_or(default, |v| v == on) {
                    " checked"
                } else {
                    ""
                };
                let _ = write!(
                    out,
                    r#"<div id="{key}" class="cbi-checkbox"><input id="widget.{key}" type="checkbox" value="{on}"{checked}{disabled}><label for="widget.{key}"></label></div>"#
                );
            }
            Kind::Rebuilders => dynlist(out, &key, disabled, row.get(name)),
            Kind::Address | Kind::Port => {
                let placeholder = if matches!(field.kind, Kind::Port) {
                    r#" placeholder="22""#
                } else {
                    ""
                };
                let _ = write!(
                    out,
                    r#"<div id="{key}"><input id="widget.{key}" type="text" class="cbi-input-text"{placeholder} value="{}"{disabled}></div>"#,
                    escape(raw.unwrap_or_default())
                );
            }
            Kind::Network { .. } => network(
                page,
                disabled,
                self.form.networks.as_ref(),
                out,
                &key,
                raw.unwrap_or_default(),
            ),
        }
        if !field.help.is_empty() {
            let _ = write!(
                out,
                r#"<div class="cbi-value-description">{}</div>"#,
                description(page.lang.tr(field.help))
            );
        }
        out.push_str("</div></div>");
    }
}

pub(super) fn view(page: &Page<'_>, form: &Form, token: &str, writable: bool) -> String {
    let disabled = if writable { "" } else { " disabled" };
    let r = Render {
        page,
        form,
        disabled,
    };
    let config = form.editor.config();
    let (title, help) = match form.editor {
        Editor::Web => (
            "HTTP(S) Access",
            r#"uHTTPd offers <abbr title="Hypertext Transfer Protocol">HTTP</abbr> or <abbr title="Hypertext Transfer Protocol Secure">HTTPS</abbr> network access."#,
        ),
        Editor::Ssh => (
            "SSH Access",
            r#"Dropbear offers <abbr title="Secure Shell">SSH</abbr> network shell access and an integrated <abbr title="Secure Copy">SCP</abbr> server"#,
        ),
        Editor::Upgrade => ("Attended Sysupgrade", "Attendedsysupgrade Configuration."),
    };
    let mut out = format!(
        r#"<div id="view" data-sections data-token="{}" data-before="{}" data-messages="{}"><div id="cbi-{config}" class="cbi-map"><h2 name="content">{}</h2><div class="cbi-map-descr">{}</div>"#,
        escape(token),
        escape(&form.baseline().to_compact()),
        messages(page),
        page.t(title),
        description(page.lang.tr(help)),
    );
    for section in form.editor.sections() {
        out.push_str("<div");
        if form.editor != Editor::Web {
            let _ = write!(out, r#" id="cbi-{config}-{}""#, section.kind);
        }
        let _ = write!(
            out,
            r#" class="cbi-section"><h3>{}</h3>"#,
            page.t(section.title)
        );
        let mut rows = form.group(section).peekable();
        if rows.peek().is_none() {
            let _ = write!(
                out,
                "<em>{}</em>",
                page.t("This section contains no values yet")
            );
        }
        for (id, row) in rows {
            let id = escape(id);
            if form.editor == Editor::Ssh {
                let _ = write!(
                    out,
                    r#"<div class="cbi-section-remove right"><button class="cbi-button" name="cbi.rts.dropbear.{id}" data-remove="{id}"{disabled}>{}</button></div>"#,
                    page.t("Delete")
                );
            }
            let _ = write!(
                out,
                r#"<div id="cbi-{config}-{id}" class="cbi-section-node" data-section-id="{id}">"#
            );
            for (index, field) in section.fields.iter().enumerate() {
                r.field(&mut out, &id, row, index, field);
            }
            out.push_str("</div>");
        }
        if form.editor == Editor::Ssh {
            let label = page.t("Add instance");
            let _ = write!(
                out,
                r#"<div class="cbi-section-create"><button class="cbi-button cbi-button-add" data-add title="{label}"{disabled}>{label}</button></div>"#
            );
        }
        out.push_str("</div>");
    }
    out.push_str("</div>");
    actions(page, disabled, &mut out);
    out.push_str("</div>");
    out
}
