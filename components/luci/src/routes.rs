//! The two routing views share the same page and the same six authorized
//! reads. ip-tiny/ip-full have a richer JSON contract than BusyBox.
mod fields;
mod network;
mod records;

use crate::bus::{Call, string};
use crate::page::{Page, escape};
use crate::session::Session;
use fields::{Cell, Table};
use network::Networks;
use owrt_ubus::json::{self, Json};
use std::fmt::Write as _;

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Format {
    Text,
    Json,
}

#[derive(Clone, Copy)]
enum Family {
    V4,
    V6,
}

impl Family {
    fn arg(self) -> &'static str {
        match self {
            Self::V4 => "-4",
            Self::V6 => "-6",
        }
    }
    fn default(self) -> &'static str {
        match self {
            Self::V4 => "0.0.0.0/0",
            Self::V6 => "::/0",
        }
    }
}

#[derive(Clone, Copy)]
enum Query {
    Neighbours,
    Routes,
    Rules,
}

impl Query {
    fn args(self, family: Family, format: Format) -> Json {
        let mut params = vec![string(family.arg())];
        if format == Format::Json {
            params.push(string("-j"));
        }
        let tail: &[&str] = match self {
            Self::Neighbours => &["neigh", "show"],
            Self::Routes => &["route", "show", "table", "all"],
            Self::Rules => &["rule", "show"],
        };
        params.extend(tail.iter().copied().map(string));
        Json::Array(params)
    }

    fn title(self, family: Family) -> &'static str {
        match (self, family) {
            (Self::Neighbours, Family::V4) => "IPv4 Neighbours",
            (Self::Neighbours, Family::V6) => "IPv6 Neighbours",
            (Self::Routes, Family::V4) => "Active IPv4 Routes",
            (Self::Routes, Family::V6) => "Active IPv6 Routes",
            (Self::Rules, Family::V4) => "Active IPv4 Rules",
            (Self::Rules, Family::V6) => "Active IPv6 Rules",
        }
    }

    fn read(self, bus: &mut impl Call, s: &Session, family: Family, format: Format) -> String {
        // file.exec performs the per-command authorization as this user.
        // An unavailable listing must not erase the other five.
        s.invoke(
            bus,
            "file",
            "exec",
            [
                ("command", string("/sbin/ip")),
                ("params", self.args(family, format)),
            ],
        )
        .ok()
        .and_then(|data| data.get("stdout")?.as_str().map(str::to_owned))
        .unwrap_or_default()
    }
}

fn field<'a>(item: &'a Json, name: &str) -> &'a str {
    item.get(name).and_then(Json::as_str).unwrap_or_default()
}

struct View<'a> {
    page: &'a Page<'a>,
    networks: Networks<'a>,
    fingerprints: &'a Json,
}

impl View<'_> {
    fn render(
        &self,
        out: &mut String,
        family: Family,
        query: Query,
        format: Format,
        listing: &str,
    ) {
        let p = self.page;
        let title = query.title(family);
        let _ = write!(out, "<h3>{}</h3>", p.t(title));
        // LuCI creates these six tables without an id. Sorting belongs to
        // the current document, unlike tables with persistent sort state.
        let table = Table { out, page: p };
        let data = if format == Format::Json {
            json::parse(listing).unwrap_or(Json::Null)
        } else {
            Json::Null
        };
        let rows = data.as_array().unwrap_or_default().iter();
        let lines = listing.trim().lines();

        match (format, query) {
            (Format::Text, Query::Neighbours) => table.write(
                ["IP address", "MAC address", "Interface"],
                lines.filter_map(|line| self.neighbour(line)),
            ),
            (Format::Json, Query::Neighbours) => table.write(
                ["Entry", "IP address", "MAC address", "Interface"],
                rows.filter_map(|entry| self.json_neighbour(entry)),
            ),
            (Format::Text, Query::Routes) => {
                table.routes(lines.filter_map(|line| self.route(family, line)))
            }
            (Format::Json, Query::Routes) => {
                table.routes(rows.filter_map(|entry| self.json_route(family, entry)))
            }
            // BusyBox's original page also renders a blank rule on empty stdout.
            (Format::Text, Query::Rules) => table.write(
                ["Priority", "Rule"],
                listing.trim().split('\n').map(records::rule),
            ),
            (Format::Json, Query::Rules) => table.write(
                [
                    "Rule",
                    "Priority",
                    "Ingress",
                    "Source",
                    "Src Port",
                    "Action",
                    "IP Protocol",
                    "Egress",
                    "Destination",
                    "Dest Port",
                    "Table",
                ],
                rows.map(|entry| self.json_rule(entry)),
            ),
        }
    }
}

pub fn view(page: &Page<'_>, bus: &mut impl Call, session: &Session, format: Format) -> String {
    let dump = session
        .invoke(bus, "network.interface", "dump", [])
        .unwrap_or(Json::Null);
    let fingerprints = if std::path::Path::new("/usr/sbin/ufpd").exists() {
        session
            .invoke(bus, "fingerprint", "fingerprint", [])
            .unwrap_or(Json::Null)
    } else {
        Json::Null
    };
    let view = View {
        page,
        networks: Networks::read(&dump),
        fingerprints: &fingerprints,
    };
    let mut out = format!(
        r##"<div id="view" data-routing=""><h2>{}</h2><p>{}</p><ul class="cbi-tabmenu"><li class="cbi-tab" data-tab="ipv4routing"><a href="#">{}</a></li><li class="cbi-tab-disabled" data-tab="ipv6routing"><a href="#">{}</a></li></ul><div data-initialized="true">"##,
        page.t("Routing"),
        page.t("The following rules are currently active on this system."),
        page.t("IPv4 Routing"),
        page.t("IPv6 Routing")
    );
    for family in [Family::V4, Family::V6] {
        let (tab, label, active) = match family {
            Family::V4 => ("ipv4routing", "IPv4 Routing", r#" data-tab-active="true""#),
            Family::V6 => ("ipv6routing", "IPv6 Routing", ""),
        };
        let _ = write!(
            out,
            r#"<div class="cbi-section" data-tab="{tab}" data-tab-title="{}"{active}>"#,
            page.t(label)
        );
        for query in [Query::Neighbours, Query::Routes, Query::Rules] {
            let listing = query.read(bus, session, family, format);
            view.render(&mut out, family, query, format, &listing);
        }
        out.push_str("</div>");
    }
    out.push_str("</div></div></div>");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{config::Theme, i18n::Catalog};

    #[test]
    fn only_twelve_read_argv_and_two_distinct_filter_contracts() {
        let fixture = json::parse(include_str!("../examples/routes-lab/ip.json")).unwrap();
        let lang = Catalog::read("en".into());
        let page = Page {
            requested_path: "admin/status/routes",
            lang: &lang,
            theme: Theme::Auto,
            host: "Atlas",
            recovery: false,
        };
        let view = View {
            page: &page,
            networks: Networks::default(),
            fingerprints: &Json::Null,
        };
        for (format, counts) in [
            (Format::Text, [3, 4, 4, 2, 3, 2]),
            (Format::Json, [2, 3, 3, 2, 2, 3]),
        ] {
            let mut results = vec![];
            for family in [Family::V4, Family::V6] {
                for query in [Query::Neighbours, Query::Routes, Query::Rules] {
                    let params = query.args(family, format);
                    let key = params
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|item| item.as_str().unwrap())
                        .collect::<Vec<_>>()
                        .join(" ");
                    let rows = fixture.get(&key).unwrap();
                    let input = match format {
                        Format::Json => rows.to_compact(),
                        Format::Text => rows
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|item| item.as_str().unwrap())
                            .collect::<Vec<_>>()
                            .join("\n"),
                    };
                    let mut out = String::new();
                    view.render(&mut out, family, query, format, &input);
                    results.push(out.matches("class=\"tr cbi-rowstyle-").count());
                    assert!(!out.contains("fe80::"));
                }
            }
            assert_eq!(results, counts);
        }
    }
}
