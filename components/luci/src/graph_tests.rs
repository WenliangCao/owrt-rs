//! Render the graph lab through the real menu, projection and templates.
use super::*;
use crate::bus::{Rpc, object, string};
use crate::config::Theme;
use crate::i18n::Catalog;
use owrt_ubus::json::{Json, parse};

struct Devices(Json);

impl Call for Devices {
    fn call(&mut self, name: &str, method: &str, args: Json) -> Rpc<Json> {
        if (name, method) == ("session", "access") {
            return Ok(object([("access", Json::Bool(true))]));
        }
        let mut key = format!("{name}.{method}");
        if let Some(name) = args.get("config").and_then(Json::as_str) {
            key.push('.');
            key.push_str(name);
        }
        self.0
            .get(&key)
            .cloned()
            .ok_or(owrt_ubus::status::NOT_FOUND)
    }
}

fn document(path: &str, devices: &mut Devices) -> String {
    let spec = |title: &str, kind: &str, order| {
        object([
            ("title", string(title)),
            ("order", Json::Int(order)),
            ("action", object([("type", string(kind))])),
        ])
    };
    let menu = crate::menu::fixture(
        &[
            ("admin", spec("Admin", "firstchild", 1)),
            ("admin/status", spec("Status", "firstchild", 1)),
            (
                "admin/status/realtime",
                spec("Realtime Graphs", "firstchild", 1),
            ),
            (LOAD, spec("Load", "view", 1)),
            (BANDWIDTH, spec("Bandwidth", "view", 2)),
            (WIRELESS, spec("Wireless", "view", 3)),
            (CONNECTIONS, spec("Connections", "view", 4)),
        ],
        None,
    );
    let session = Session {
        id: String::new(),
        token: String::new(),
        acl: Json::Null,
    };
    let page = Page {
        requested_path: path,
        lang: &Catalog::read("en".into()),
        theme: Theme::Auto,
        host: "Graph fixture",
        recovery: false,
    };
    let body = render(&page, path, devices, &session);
    page.frame(
        &menu,
        &menu.resolve(path, true).unwrap(),
        &body,
        &Default::default(),
    )
}

#[test]
fn no_initial_values_or_invented_endpoints() {
    let mut bus = Devices(Json::Null);
    for path in [LOAD, BANDWIDTH, WIRELESS, CONNECTIONS] {
        let html = document(path, &mut bus);
        assert!(html.contains("/luci-static/rs/graph.css?v="));
        assert!(html.contains(r#"id="pause-notice" hidden"#));
        assert!(html.contains(r#"data-state="loading""#));
        assert_eq!(
            html.contains("rt-no-device"),
            matches!(path, BANDWIDTH | WIRELESS)
        );
        assert_eq!(html.contains("data-sample"), path == BANDWIDTH);
        assert_eq!(html.contains("filter-connections"), path == CONNECTIONS);
        assert_eq!(
            html.contains(r#"<dialog id="flow-detail""#),
            path == CONNECTIONS
        );
        assert!(!html.contains(r#"<li data-tab=""#));
        assert!(!html.contains("0.00 bit/s"));
    }
}

#[test]
#[ignore = "writes HTML into the graph lab directory on request"]
fn export_browser_cases() {
    let work = std::path::PathBuf::from(std::env::var_os("LUCI_GRAPH_LAB").unwrap());
    let input =
        std::fs::read_to_string("../../docs/reviews/luci-interface-graphs/inputs.json").unwrap();
    let mut devices = Devices(parse(&input).unwrap().get("root").unwrap().clone());
    for path in [LOAD, BANDWIDTH, WIRELESS, CONNECTIONS] {
        let html = document(path, &mut devices);
        if matches!(path, BANDWIDTH | WIRELESS) {
            assert!(html.contains("Atlas &amp; Orion"));
            assert!(html.contains("phy0-mesh0"));
        }
        std::fs::write(work.join(path.rsplit('/').next().unwrap()), html).unwrap();
    }
}
