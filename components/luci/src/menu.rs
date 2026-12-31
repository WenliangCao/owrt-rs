//! Installed declarative LuCI routes. Discovery, visibility and authorization
//! are separate: a direct URL cannot bypass a hidden parent's permissions.

use crate::bus::{object, string};
use crate::config;
use owrt_ubus::json::{self, Json};
use owrt_uci::{OptionValue, Package, Section};
use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Read};
use std::os::unix::fs::PermissionsExt;

#[derive(Default)]
struct Dependencies {
    packages: BTreeMap<String, Option<Package>>,
    paths: BTreeMap<String, io::Result<fs::Metadata>>,
    directories: BTreeMap<String, bool>,
}

impl Dependencies {
    fn filesystem(&mut self, path: &str, kind: &Json) -> bool {
        let kind = kind.as_str();
        if kind == Some("directory") {
            return *self.directories.entry(path.into()).or_insert_with(|| {
                fs::read_dir(path).is_ok_and(|mut d| matches!(d.next(), Some(Ok(_))))
            });
        }
        let stat = || fs::metadata(path);
        match kind {
            Some("file" | "executable" | "absent") => {
                match (kind, self.paths.entry(path.into()).or_insert_with(stat)) {
                    (Some("file"), Ok(m)) => m.is_file(),
                    (Some("executable"), Ok(m)) => {
                        m.is_file() && m.permissions().mode() & 0o100 != 0
                    }
                    (Some("absent"), Err(e)) => e.kind() == io::ErrorKind::NotFound,
                    _ => false,
                }
            }
            _ => false,
        }
    }
}

fn section(s: &Section, opts: &Json) -> bool {
    match opts {
        Json::Str(kind) => s.ty == *kind,
        Json::Bool(true) => true,
        Json::Object(required) => required.iter().all(|(name, v)| {
            let Some(index) = s.find_option(name) else {
                return false;
            };
            match &s.options[index].value {
                OptionValue::Str(bytes) => {
                    v == &Json::Bool(true) || v.as_bytes() == Some(&bytes[..])
                }
                OptionValue::List(list) => list.iter().any(|b| v.as_bytes() == Some(&b[..])),
            }
        }),
        _ => false,
    }
}

fn uci(cache: &mut BTreeMap<String, Option<Package>>, name: &str, query: &Json) -> bool {
    let Some(package) = cache
        .entry(name.to_owned())
        .or_insert_with(|| config::load(name))
    else {
        return false;
    };
    match query {
        Json::Bool(true) => !package.sections.is_empty(),
        Json::Object(entries) => entries.iter().all(|(selector, opts)| {
            package.sections.iter().any(|s| {
                let matched = match selector.strip_prefix('@') {
                    Some(kind) => kind == s.ty,
                    None => selector == &s.name,
                };
                matched && section(s, opts)
            })
        }),
        _ => false,
    }
}

fn alternatives(input: Option<&Json>, mut predicate: impl FnMut(&str, &Json) -> bool) -> bool {
    let Some(input) = input else {
        return true;
    };
    input
        .as_array()
        .unwrap_or(std::slice::from_ref(input))
        .iter()
        .any(|variant| {
            let Json::Object(all) = variant else {
                return false;
            };
            all.iter().all(|(k, v)| predicate(k, v))
        })
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Access {
    Denied,
    Read,
    Write,
}

fn access(required: Option<&Json>, acl: Option<&Json>) -> Access {
    let Some(groups) = required else {
        return Access::Write;
    };
    let Some(groups) = groups.as_array() else {
        return Access::Denied;
    };
    let mut write = groups.is_empty();
    for group in groups {
        let Some(rights) =
            acl.and_then(|root| root.get("access-group")?.get(group.as_str()?)?.as_array())
        else {
            return Access::Denied;
        };
        if rights.iter().any(|right| right.as_str() == Some("write")) {
            write = true;
        } else if !rights.iter().any(|right| right.as_str() == Some("read")) {
            return Access::Denied;
        }
    }
    if write { Access::Write } else { Access::Read }
}

pub struct Node {
    pub name: String,
    pub children: Vec<Node>,
    fields: Json,
    ready: bool,
    wildcard: bool,
    access: Access,
}

impl Node {
    fn new(name: &str) -> Self {
        Self {
            name: name.into(),
            children: vec![],
            fields: object([]),
            ready: true,
            wildcard: false,
            access: Access::Write,
        }
    }
    fn insert(&mut self, path: &str, spec: Json, cache: &mut Dependencies, acl: Option<&Json>) {
        if path.split('/').count() > 32 {
            return;
        }
        let mut node = self;
        for token in path.split('/').filter(|s| !s.is_empty()) {
            if token == "*" {
                node.wildcard = true;
                break;
            }
            let i = node
                .children
                .iter()
                .position(|n| n.name == token)
                .unwrap_or_else(|| {
                    node.children.push(Self::new(token));
                    node.children.len() - 1
                });
            node = &mut node.children[i];
        }
        let deps = |key| spec.get("depends").and_then(|d| d.get(key));
        node.ready = alternatives(deps("fs"), |k, v| cache.filesystem(k, v))
            && alternatives(deps("uci"), |k, v| uci(&mut cache.packages, k, v));
        node.access = access(deps("acl"), acl);
        let Json::Object(mut fields) = spec else {
            node.ready = false;
            return;
        };
        fields.retain(|(name, _)| {
            matches!(
                name.as_str(),
                "action"
                    | "auth"
                    | "cors"
                    | "depends"
                    | "order"
                    | "setgroup"
                    | "setuser"
                    | "title"
                    | "firstchild_ineligible"
            )
        });
        node.fields = Json::Object(fields);
    }

    pub fn read(acl: Option<&Json>) -> io::Result<Self> {
        let mut root = Self::new("");
        root.fields = object([("action", object([("type", string("firstchild"))]))]);
        let mut names = fs::read_dir("/usr/share/luci/menu.d")?
            .map(|f| f.map(|f| f.path()))
            .collect::<io::Result<Vec<_>>>()?;
        names.sort();
        let mut cache = Dependencies::default();
        let mut remaining = 1 << 20;
        for name in names
            .into_iter()
            .filter(|name| name.extension().is_some_and(|s| s == "json"))
        {
            let mut data = Vec::new();
            fs::File::open(name)?
                .take(remaining + 1)
                .read_to_end(&mut data)?;
            remaining = remaining
                .checked_sub(data.len() as u64)
                .ok_or_else(|| io::Error::other("menu too large"))?;
            let Ok(Json::Object(routes)) = json::parse_unique(&data) else {
                continue;
            };
            for (name, spec) in routes {
                root.insert(&name, spec, &mut cache, acl);
            }
        }
        Ok(root)
    }

    pub fn visible(&self) -> bool {
        self.ready && self.access != Access::Denied
    }

    pub fn json(&self) -> Json {
        let mut fields = match &self.fields {
            Json::Object(v) => v.clone(),
            _ => vec![],
        };
        if !self.name.is_empty() {
            fields.push(("satisfied".into(), Json::Bool(self.visible())));
        }
        if self.access == Access::Read {
            fields.push(("readonly".into(), Json::Bool(true)));
        }
        if self.wildcard {
            fields.push(("wildcard".into(), Json::Bool(true)));
            if let Some(action) = self.fields.get("action") {
                fields.push(("wildcardaction".into(), action.clone()));
            }
        }
        if !self.children.is_empty() {
            fields.push((
                "children".into(),
                Json::Object(
                    self.children
                        .iter()
                        .map(|n| (n.name.clone(), n.json()))
                        .collect(),
                ),
            ));
        }
        Json::Object(fields)
    }

    pub fn title(&self) -> &str {
        self.fields
            .get("title")
            .and_then(Json::as_str)
            .unwrap_or("")
    }
    pub fn order(&self) -> i64 {
        match self.fields.get("order") {
            Some(Json::Int(i)) => (*i).min(9999),
            _ => 9999,
        }
    }
    pub fn action(&self, key: &str) -> Option<&str> {
        self.fields.get("action")?.get(key)?.as_str()
    }

    fn first(&self, logged_in: bool) -> Option<Vec<&Self>> {
        let mut children = self
            .children
            .iter()
            .filter(|child| {
                child.ready
                    && (!logged_in || child.visible())
                    && !child.title().is_empty()
                    && child.fields.get("firstchild_ineligible") != Some(&Json::Bool(true))
            })
            .collect::<Vec<_>>();
        children.sort_by_key(|child| {
            child.order()
                + if child.fields.get("auth").and_then(|v| v.get("login"))
                    == Some(&Json::Bool(true))
                {
                    10000
                } else {
                    0
                }
        });
        for child in children {
            match child.action("type") {
                Some("firstchild") => {
                    if let Some(mut found) = child.first(logged_in) {
                        found.insert(0, child);
                        return Some(found);
                    }
                }
                Some(_) => return Some(vec![child]),
                None => {}
            }
        }
        None
    }

    pub fn resolve(&self, path: &str, logged_in: bool) -> Option<Route<'_>> {
        let mut route = self.direct(path, logged_in)?;
        let mut seen = Vec::new();
        while route.node.action("type") == Some("alias") {
            let target = route.node.action("path")?;
            if seen.contains(&target) {
                return None;
            }
            seen.push(target);
            let mut next = self.direct(target, logged_in)?;
            next.allowed &= route.allowed;
            next.writable &= route.writable;
            next.cors &= route.cors;
            next.aliased = true;
            route = next;
        }
        Some(route)
    }

    fn direct(&self, path: &str, logged_in: bool) -> Option<Route<'_>> {
        let mut trail = Vec::new();
        let mut node = self;
        let mut tokens = path.split('/').filter(|s| !s.is_empty()).peekable();
        while let Some(token) = tokens.next() {
            match node.children.iter().find(|child| child.name == token) {
                Some(child) if child.ready => {
                    node = child;
                    trail.push(node);
                }
                // A declared but unavailable tab on an alias falls back
                // to the parent's default page (fw4 + fw3-only Custom).
                // Never drop ACLs, unknown segments or additional suffixes.
                Some(child)
                    if tokens.peek().is_none()
                        && node.action("type") == Some("alias")
                        && child.fields.get("depends").is_some_and(|d| {
                            d.get("acl").is_none()
                                && (d.get("fs").is_some() || d.get("uci").is_some())
                        })
                        && child.action("type") == Some("view") =>
                {
                    break;
                }
                _ if node.wildcard => break,
                _ => return None,
            }
        }
        // An explicit, existing but forbidden parent is a 403 even if none
        // of its children is accessible. Keep unrelated unknown paths 404.
        if node.action("type") == Some("firstchild")
            && (!logged_in || trail.iter().all(|n| n.visible()))
        {
            trail.extend(node.first(logged_in)?);
        }
        let node = *trail.last()?;
        let path = trail
            .iter()
            .map(|child| child.name.as_str())
            .collect::<Vec<_>>()
            .join("/");
        Some(Route {
            aliased: false,
            node,
            path,
            allowed: trail.iter().all(|n| n.visible()),
            writable: trail.iter().all(|n| n.access == Access::Write),
            cors: trail
                .iter()
                .any(|n| n.fields.get("cors") == Some(&Json::Bool(true))),
        })
    }
}

pub struct Route<'a> {
    pub aliased: bool,
    pub path: String,
    pub node: &'a Node,
    pub allowed: bool,
    pub writable: bool,
    pub cors: bool,
}

#[cfg(test)]
mod tests {
    #[test]
    fn dashboard_and_search_follow_parent_and_alias_permissions() {
        let mut menu = Node::new("");
        let mut cache = Dependencies::default();
        for (path, spec) in [
            (
                "admin/status",
                r#"{"title":"Status","action":{"type":"firstchild"}}"#,
            ),
            (
                "admin/status/overview",
                r#"{"title":"Overview","action":{"type":"template"}}"#,
            ),
            (
                "admin/status/logs",
                r#"{"title":"Private alias","action":{"type":"alias","path":"admin/status/logs/syslog"}}"#,
            ),
            (
                "admin/status/logs/syslog",
                r#"{"title":"Private log","action":{"type":"view"},"depends":{"acl":["private"]}}"#,
            ),
            (
                "admin/logout",
                r#"{"title":"Logout","action":{"type":"function"}}"#,
            ),
        ] {
            menu.insert(path, json::parse(spec).unwrap(), &mut cache, None);
        }
        let lang = crate::i18n::Catalog::read("en".into());
        let page = crate::page::Page {
            requested_path: "admin/status/overview",
            lang: &lang,
            theme: crate::config::Theme::Auto,
            host: "Atlas",
            recovery: false,
        };
        let body = page.frame(
            &menu,
            &menu.resolve(page.requested_path, true).unwrap(),
            "",
            &Default::default(),
            true,
        );
        assert!(body.contains("?view=overview"));
        assert!(!body.contains("Private"));
        let (nav, palette) = body.split_once(r#"id="lx-results""#).unwrap();
        assert!(nav.contains("admin/logout"));
        assert!(!palette.contains("admin/logout"));
        assert!(palette.contains("Dashboard"));
        menu.insert("admin/status",json::parse(r#"{"title":"Status","action":{"type":"firstchild"},"depends":{"acl":["private"]}}"#).unwrap(),&mut cache,None);
        assert!(!page.not_found(&menu).contains("Dashboard"));
    }

    #[test]
    fn unresolved_document_retains_404_chrome_without_exposing_denied_menu_items() {
        let mut menu = Node::new("");
        let mut packages = Dependencies::default();
        menu.insert(
            "admin/status/overview",
            json::parse(
                r#"{"title":"Public fixture","action":{"type":"view","path":"status/overview"}}"#,
            )
            .unwrap(),
            &mut packages,
            None,
        );
        menu.insert(
            "admin/status/admin-only",
            json::parse(r#"{"title":"Hidden fixture","action":{"type":"view","path":"status/example"},"depends":{"acl":["restricted-fixture"]}}"#).unwrap(),
            &mut packages,
            None,
        );
        menu.insert(
            "admin/status",
            json::parse(r#"{"title":"Status","action":{"type":"firstchild"}}"#).unwrap(),
            &mut packages,
            None,
        );
        assert!(menu.resolve("admin/status/obsolete", true).is_none());
        let forbidden = menu.resolve("admin/status/admin-only", true).unwrap();
        assert!(!forbidden.allowed);
        let lang = crate::i18n::Catalog::read(String::new());
        let page = crate::page::Page {
            requested_path: "admin/status/obsolete",
            lang: &lang,
            theme: crate::config::Theme::Auto,
            host: "Synthetic",
            recovery: true,
        };
        let text = page.not_found(&menu);
        for feature in [
            "<h2 name=\"content\">404 Not Found</h2>",
            "<p>Sorry, the object you requested was not found.</p>",
            "No page is registered at '/admin/status/obsolete'.",
            "<tt>Unable to dispatch: /cgi-bin/luci/admin/status/obsolete</tt>",
            "Public fixture",
            "JavaScript required!",
            "id=\"tabmenu\" style=\"display:none\"",
            "</body></html>",
        ] {
            assert!(text.contains(feature), "missing {feature}");
        }
        for detail in [
            "Hidden fixture",
            "No password set!",
            "install a firmware upgrade",
            "/tmp/luci-indexcache",
        ] {
            assert!(!text.contains(detail), "unexpected {detail}");
        }
        let escaped = crate::page::Page {
            requested_path: "admin/notes&draft",
            ..page
        }
        .not_found(&menu);
        assert!(escaped.contains("/cgi-bin/luci/admin/notes&amp;draft"));
        assert!(!escaped.contains("admin/notes&draft"));
        let mut wire = Vec::new();
        crate::cgi::Response::empty(crate::cgi::Status::NotFound)
            .body(text)
            .send(&mut wire)
            .unwrap();
        let http = String::from_utf8(wire).unwrap();
        assert!(http.starts_with("Status: 404 Not Found\r\n"));
        assert!(http.contains("content-type: text/html; charset=UTF-8\r\n"));
    }

    use super::*;
    #[test]
    fn filesystem_dependencies_share_stat_not_directory_contents() {
        let root = std::env::temp_dir().join(format!("owrt-luci-menu-deps-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let executable = root.join("tool");
        let alias = root.join("alias");
        fs::write(&executable, []).unwrap();
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o100)).unwrap();
        std::os::unix::fs::symlink(&executable, &alias).unwrap();
        let tool = executable.to_str().unwrap();
        let link = alias.to_str().unwrap();
        let dir = root.to_str().unwrap();
        let mut deps = Dependencies::default();
        for path in [tool, link] {
            assert!(deps.filesystem(path, &string("file")));
            assert!(deps.filesystem(path, &string("executable")));
            assert!(!deps.filesystem(path, &string("absent")));
        }
        assert!(deps.filesystem(dir, &string("directory")));
        assert!(!deps.filesystem(dir, &string("executable")));
        assert_eq!(deps.paths.len(), 3);
        assert_eq!(deps.directories.len(), 1);
        fs::remove_file(executable).unwrap();
        // Changes are visible on the next menu build, never fed into ACLs.
        assert!(!deps.filesystem(link, &string("absent")));
        let mut fresh = Dependencies::default();
        assert!(fresh.filesystem(link, &string("absent")));
        assert!(!fresh.filesystem(link, &string("executable")));
        assert_eq!(fresh.paths.len(), 1);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn all_groups_required_even_if_one_has_write_access() {
        let req = Json::Array(vec![string("a"), string("b")]);
        let acl = |right: &str| {
            object([(
                "access-group",
                object([
                    ("a", Json::Array(vec![string("read")])),
                    ("b", Json::Array(vec![string(right)])),
                ]),
            )])
        };
        assert_eq!(access(Some(&req), None), Access::Denied);
        for (permission, expected) in [
            ("none", Access::Denied),
            ("read", Access::Read),
            ("write", Access::Write),
        ] {
            assert_eq!(access(Some(&req), Some(&acl(permission))), expected);
        }
    }

    #[test]
    fn aliases_keep_both_access_checks_and_never_loop() {
        let mut root = Node::new("");
        let mut cache = Dependencies::default();
        let alias = |target: &str| {
            object([(
                "action",
                object([("type", string("alias")), ("path", string(target))]),
            )])
        };
        let restricted = object([(
            "depends",
            object([("acl", Json::Array(vec![string("operator")]))]),
        )]);
        root.insert("admin/restricted", restricted, &mut cache, None);
        root.insert("admin/restricted/item", object([]), &mut cache, None);
        root.insert(
            "admin/logs",
            alias("admin/restricted/item"),
            &mut cache,
            None,
        );
        root.insert(
            "admin/restricted/link",
            alias("admin/open"),
            &mut cache,
            None,
        );
        root.insert("admin/open", object([]), &mut cache, None);
        let route = root.resolve("admin/logs", true).unwrap();
        assert_eq!(route.path, "admin/restricted/item");
        assert!(route.aliased && !route.allowed && !route.writable);
        assert!(!root.resolve("admin/restricted/link", true).unwrap().allowed);
        root.insert("admin/a", alias("admin/b"), &mut cache, None);
        root.insert("admin/b", alias("admin/a"), &mut cache, None);
        assert!(root.resolve("admin/a", true).is_none());
    }

    #[test]
    fn only_a_declared_unavailable_tab_falls_back_to_its_parent_alias() {
        let mut root = Node::new("");
        let mut cache = Dependencies::default();
        let alias = object([(
            "action",
            object([("type", string("alias")), ("path", string("fw/zones"))]),
        )]);
        root.insert("fw", alias, &mut cache, None);
        root.insert("fw/zones", object([]), &mut cache, None);
        let tab = |acl: bool| {
            let mut deps = vec![("fs".to_owned(), object([("/dev/null", string("file"))]))];
            if acl {
                deps.push(("acl".to_owned(), Json::Array(vec![string("operator")])));
            }
            object([
                ("action", object([("type", string("view"))])),
                ("depends", Json::Object(deps)),
            ])
        };
        root.insert("fw/custom", tab(false), &mut cache, None);
        root.insert("fw/restricted", tab(true), &mut cache, None);
        cache.packages.insert("wireless".to_owned(), None);
        root.insert(
            "fw/radio",
            object([
                ("action", object([("type", string("view"))])),
                (
                    "depends",
                    object([("uci", object([("wireless", Json::Bool(true))]))]),
                ),
            ]),
            &mut cache,
            None,
        );
        assert!(root.resolve("fw/radio", true).unwrap().aliased);
        let route = root.resolve("fw/custom", true).unwrap();
        assert_eq!(route.path, "fw/zones");
        assert!(route.allowed && route.aliased);
        for path in ["fw/missing", "fw/custom/child", "fw/restricted"] {
            assert!(root.resolve(path, true).is_none());
        }
        root.insert(
            "fw/zones",
            object([(
                "depends",
                object([("acl", Json::Array(vec![string("operator")]))]),
            )]),
            &mut cache,
            None,
        );
        assert!(!root.resolve("fw/custom", true).unwrap().allowed);
    }

    #[test]
    fn inaccessible_firstchild_is_still_an_explicit_acl_denial() {
        let mut root = Node::new("");
        let mut cache = Dependencies::default();
        let locked = |action: &str| {
            object([
                (
                    "depends",
                    object([("acl", Json::Array(vec![string("operator")]))]),
                ),
                ("title", string("Administration")),
                ("action", object([("type", string(action))])),
            ])
        };
        root.insert("admin/service", locked("firstchild"), &mut cache, None);
        root.insert("admin/service/form", locked("view"), &mut cache, None);
        assert!(!root.resolve("admin/service", true).unwrap().allowed);
        assert_eq!(
            root.resolve("admin/service", false).unwrap().path,
            "admin/service/form"
        );
        assert!(root.resolve("admin/service/unknown", true).is_none());
    }

    #[test]
    fn an_explicit_child_cannot_bypass_the_parent() {
        let mut root = Node::new("");
        let mut cache = Dependencies::default();
        root.insert(
            "admin",
            object([(
                "depends",
                object([("acl", Json::Array(vec![string("operator")]))]),
            )]),
            &mut cache,
            None,
        );
        root.insert(
            "admin/network",
            object([("title", string("Network"))]),
            &mut cache,
            None,
        );
        assert!(!root.resolve("admin/network", true).unwrap().allowed);
        assert!(root.resolve("admin/other", true).is_none());
    }
}
