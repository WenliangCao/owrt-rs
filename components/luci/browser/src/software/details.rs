//! Explain the package manager's plan, including alternative providers.
//! This is a preview, not an independent package solver.
use super::*;
use crate::amount::bytes;
use std::{collections::BTreeSet, fmt::Write as _};

struct Tree<'a> {
    app: &'a App,
    data: &'a Database,
    seen: BTreeSet<String>,
    count: usize,
    total: i64,
    errors: String,
    budget: usize,
}

impl<'a> Tree<'a> {
    fn new(app: &'a App, data: &'a Database) -> Self {
        Self {
            app,
            data,
            seen: BTreeSet::new(),
            count: 0,
            total: 0,
            errors: String::new(),
            budget: 2048,
        }
    }
    fn add(&mut self, p: &Package) {
        self.count += 1;
        self.total = self.total.saturating_add(p.size());
    }
    fn error(&mut self, key: &str, args: &[&str]) {
        let _ = write!(self.errors, "<li>{}</li>", self.app.rich(key, args));
    }
    fn status(&mut self, p: &Package, dep: Dependency<'_>) -> String {
        let name = escape(&p.name);
        if dep.satisfied(&p.version) {
            if p.installed {
                return format!(
                    r#"<span class="label notice">{}</span>"#,
                    self.app.t("present")
                );
            }
            self.add(p);
            return format!(r#"<span class="label">{}</span>"#, self.app.t("absent"));
        }
        if p.installed
            && let Some(new) = self
                .data
                .available
                .providers(&p.name)
                .find(|other| dep.satisfied(&other.version))
        {
            self.add(new);
            let tip = self.app.rich("requires", &[&name, &escape(&new.version)]);
            return format!(
                r#"<span class="label" data-tooltip="{tip}">{}</span>"#,
                self.app.t("needs")
            );
        }
        let requirement = if dep.op == "=" {
            table::version(dep.version)
        } else {
            format!("{} {}", escape(dep.op), table::version(dep.version))
        };
        self.error(
            if p.installed { "badLocal" } else { "badFeed" },
            &[&name, &requirement, &table::version(&p.version)],
        );
        let tip = self.app.rich(
            "constraint",
            &[&escape(dep.op), &escape(dep.version), &escape(&p.version)],
        );
        format!(
            r#"<span class="label warning" data-tooltip="{tip}">{}</span>"#,
            self.app.t("incompatible")
        )
    }
    fn list(&mut self, deps: &[String], depth: Option<u8>) -> Result<String> {
        let mut out = String::new();
        for raw in deps {
            if raw == "libc" {
                continue;
            }
            let dep = Dependency::parse(raw);
            if !self.seen.insert(dep.name.to_owned()) {
                continue;
            }
            if depth == Some(0) {
                return Err(JsValue::NULL);
            }
            self.budget = self.budget.checked_sub(1).ok_or(JsValue::NULL)?;
            let mut sub = Vec::new();
            let mut names = BTreeSet::new();
            let data = self.data;
            out.push_str("<li>");
            for provider in data
                .installed
                .providers(dep.name)
                .chain(data.available.providers(dep.name))
            {
                if !names.insert(&provider.name) {
                    continue;
                }
                self.budget = self.budget.checked_sub(1).ok_or(JsValue::NULL)?;
                let p = data
                    .installed
                    .get(&provider.name)
                    .or_else(|| data.available.get(&provider.name))
                    .ok_or(JsValue::NULL)?;
                if names.len() > 1 {
                    out.push_str(" | ");
                }
                let tip = if p.description.is_empty() {
                    String::new()
                } else {
                    format!(r#" data-tooltip="{}""#, escape(&p.description))
                };
                let suffix = if p.unpacked > 0 {
                    format!(" ({})", bytes(p.unpacked))
                } else if p.download > 0 {
                    format!(" (~{})", bytes(p.download))
                } else {
                    String::new()
                };
                let _ = write!(
                    out,
                    "<span{tip}>{}{suffix}<!----> {}</span>",
                    escape(&p.name),
                    self.status(p, dep)
                );
                if depth.is_some() {
                    if sub.len() + p.depends.len() > 2048 {
                        return Err(JsValue::NULL);
                    }
                    sub.extend(p.depends.iter().cloned());
                }
            }
            if names.is_empty() {
                let name = escape(dep.name);
                self.error("unmet", &[&name]);
                let _ = write!(
                    out,
                    r#"<span>{name}<!----> <span class="label warning">{}</span></span>"#,
                    self.app.t("missing")
                );
            }
            if let Some(level) = depth
                && !sub.is_empty()
            {
                out.push_str(&self.list(&sub, Some(level - 1))?);
            }
            out.push_str("</li>");
        }
        Ok(if out.is_empty() {
            out
        } else {
            format!(r#"<ul class="deps">{out}</ul>"#)
        })
    }
}

impl App {
    fn info(&self, version: &str, repo: Option<&Package>) -> (String, String) {
        let size = match repo {
            Some(p) if p.unpacked > 0 => self.rich("unpacked", &[&bytes(p.unpacked)]),
            Some(p) if p.download > 0 => self.rich("compressed", &[&bytes(p.download)]),
            _ => self.t("unknown"),
        };
        let header = format!(
            "<li><strong>{}:</strong> {}</li><li><strong>{}:</strong> {size}</li>",
            self.t("version"),
            escape(version),
            self.t("size")
        );
        let desc = repo
            .filter(|p| !p.description.is_empty())
            .map_or_else(String::new, |p| {
                format!(
                    "<div><h5>{}</h5><p>{}</p></div>",
                    self.t("description"),
                    escape(&p.description)
                )
            });
        (header, desc)
    }
    pub(super) fn detail(&self, name: &str, action: &str) -> Result {
        let data = self.data.borrow();
        let pkg = data.available.get(name).ok_or(JsValue::NULL)?;
        let (mut info, description) = self.info(&pkg.version, Some(pkg));
        let mut tree = Tree::new(self, &data);
        tree.add(pkg);
        let deps = tree.list(&pkg.depends, Some(48))?;
        if !deps.is_empty() {
            let _ = write!(
                info,
                "<li><strong>{}:</strong>{deps}</li>",
                self.t("depends")
            );
        }
        let extra = data.suggestions(name);
        let mut translations = Tree::new(self, &data);
        let mut boxes = String::new();
        let off = self.disabled();
        if !extra.is_empty() {
            let list = translations.list(&extra, None)?;
            let _ = write!(
                info,
                "<li><strong>{}:</strong>{list}</li>",
                self.t("suggestions")
            );
            let _ = write!(
                boxes,
                r#"<p><label class="cbi-checkbox"><input id="i18ninstall-cb" name="i18ninstall" type="checkbox" checked{off}> <label for="i18ninstall-cb"></label> <!---->{}</label></p>"#,
                self.t("bundle")
            );
        }
        let _ = write!(
            boxes,
            r#"<p><label class="cbi-checkbox"><input id="overwrite-cb" type="checkbox" name="overwrite"{off}> <label for="overwrite-cb"></label> <!---->{}</label></p>"#,
            self.t("overwrite")
        );
        let report = if tree.errors.is_empty() {
            let cost = self.rich("total", &[&bytes(tree.total), &tree.count.to_string()]);
            let more = if translations.total > 0 {
                self.rich("additional", &[&bytes(translations.total)])
            } else {
                String::new()
            };
            format!("<p>{cost}<!----> <!---->{more}</p>")
        } else {
            format!(r#"<ul class="errors">{}</ul>"#, tree.errors)
        };
        let title = self.rich("detail", &[&escape(name)]);
        let verb = match action {
            "install" => "install",
            "upgrade" => "upgrade",
            _ => return Err(JsValue::NULL),
        };
        let html = format!(
            r#"<h4>{title}</h4><ul>{info}</ul>{description}{report}<div><hr>{boxes}</div><div class="right"><div class="btn" data-ui="cancel">{}</div> <div class="btn cbi-button-action" data-command="{verb}" data-package="{}" data-ui="accept"{off}>{}</div></div>"#,
            self.t("cancel"),
            escape(name),
            self.t("add")
        );
        self.open(
            &html,
            Phase::Detail {
                verb,
                name: name.to_owned(),
                extra,
            },
        )
    }
    pub(super) fn remove(&self, name: &str) -> Result {
        let data = self.data.borrow();
        let pkg = data.installed.get(name).ok_or(JsValue::NULL)?;
        let (info, description) = self.info(&pkg.version, data.available.get(name));
        let key = escape(name);
        let title = self.rich("removing", &[&key]);
        let check = if self.apk {
            " disabled"
        } else {
            self.disabled()
        };
        let html = format!(
            r#"<h4>{title}</h4><ul>{info}</ul>{description}<div style="display:flex; justify-content:space-between; flex-wrap:wrap"><label class="cbi-checkbox" style="float:left"><input id="autoremove-cb" type="checkbox" checked name="autoremove"{check}> <label for="autoremove-cb"></label> <!---->{}</label><div style="flex-grow:1" class="right"><div class="btn" data-ui="cancel">{}</div> <div data-command="remove" data-package="{key}" class="btn cbi-button-negative" data-ui="accept"{}>{}</div></div></div>"#,
            self.t("auto"),
            self.t("cancel"),
            self.disabled(),
            self.t("del")
        );
        self.open(&html, Phase::Remove(name.to_owned()))
    }
}
