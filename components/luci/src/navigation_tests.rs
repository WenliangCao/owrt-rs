use super::*;
use crate::bus::{object, string};
use crate::i18n::Catalog;
use owrt_ubus::json::Json;

fn with_page(lang: &str, host: &str, check: impl FnOnce(&Page<'_>)) {
    let catalog = Catalog::read(lang.to_owned());
    let page = Page {
        requested_path: "admin/status/overview",
        lang: &catalog,
        theme: crate::config::Theme::Auto,
        host,
        recovery: false,
    };
    check(&page);
}

fn entry(title: &str, kind: Option<&str>, order: i64) -> Json {
    let mut fields = vec![
        ("title".into(), string(title)),
        ("order".into(), Json::Int(order)),
    ];
    if let Some(kind) = kind {
        fields.push(("action".into(), object([("type", string(kind))])));
    }
    Json::Object(fields)
}

fn guarded(mut spec: Json, group: &str) -> Json {
    if let Json::Object(fields) = &mut spec {
        fields.push((
            "depends".into(),
            object([("acl", Json::Array(vec![string(group)]))]),
        ));
    }
    spec
}

fn reader_acl() -> Json {
    object([(
        "access-group",
        object([("reader", Json::Array(vec![string("read")]))]),
    )])
}

fn render(page: &Page<'_>, menu: &Node, path: &str) -> String {
    let mut out = String::new();
    let secondary = page.navigation(menu, path, "OpenWrt <test>", &mut out);
    out.push_str(&secondary);
    out
}

fn menu_entries(
    extra: impl IntoIterator<Item = (&'static str, Json)>,
) -> Vec<(&'static str, Json)> {
    let mut entries = vec![
        (
            "admin",
            entry("Administration fixture", Some("firstchild"), 0),
        ),
        (
            "admin/status",
            entry("Status fixture", Some("firstchild"), 0),
        ),
        (
            "admin/network",
            entry("Network fixture", Some("firstchild"), 0),
        ),
        (
            "admin/system",
            entry("System fixture", Some("firstchild"), 0),
        ),
    ];
    entries.extend(extra);
    entries
}

#[test]
fn route_groups_cover_installed_sections_and_missing_paths_are_bounded() {
    for (path, expected) in [
        ("admin/status/overview", 0),
        ("admin/status/routes", 1),
        ("admin/status/routesj", 1),
        ("admin/network/network", 1),
        ("admin/network/routes", 1),
        ("admin/network/dhcp", 1),
        ("admin/network/dns", 1),
        ("admin/status/realtime/load", 2),
        ("admin/status/realtime/bandwidth", 2),
        ("admin/status/realtime/connections", 2),
        ("admin/network/wireless", 3),
        ("admin/status/channel_analysis", 3),
        ("admin/status/logs/syslog", 4),
        ("admin/status/logs/dmesg", 4),
        ("admin/status/nftables", 5),
        ("admin/status/nftables/iptables", 5),
        ("admin/status/iptables", 5),
        ("admin/network/firewall/zones", 5),
        ("admin/network/firewall/custom", 5),
        ("admin/status/processes", 6),
        ("admin/network/diagnostics", 6),
        ("admin/system/system", 7),
        ("admin/system/attendedsysupgrade/overview", 7),
        ("admin/services", 7),
        ("admin/logout", 8),
        ("admin/status", 1),
        ("admin/network", 1),
    ] {
        let actual = group(path);
        assert_eq!(actual, expected, "unexpected group for {path}");
        assert!(
            actual < MODULES.len(),
            "group for {path} has no module label"
        );
    }
    for path in [
        "",
        "admin",
        "admin/status/not-installed",
        "admin/system/not-installed",
    ] {
        let actual = group(path);
        assert!(
            actual < MODULES.len(),
            "group for {path} has no module label"
        );
        assert_ne!(actual, 8, "missing path must not select the logout entry");
    }
}

#[test]
fn module_metadata_has_distinct_nonempty_labels_and_ends_with_logout() {
    let mut english = std::collections::BTreeSet::new();
    let mut chinese = std::collections::BTreeSet::new();
    for (en, zh) in MODULES {
        assert!(!en.trim().is_empty());
        assert!(!zh.trim().is_empty());
        assert!(english.insert(en), "duplicate English module label: {en}");
        assert!(chinese.insert(zh), "duplicate Chinese module label: {zh}");
    }
    assert_eq!(MODULES[8], ("Log out", "退出"));
}

#[test]
fn all_navigation_icons_are_self_contained_svg_on_the_shared_grid() {
    for index in 0..=27 {
        let drawing = icon(index);
        assert!(drawing.starts_with("<svg "));
        assert!(drawing.ends_with("</svg>"));
        assert!(drawing.contains(r#"viewBox="0 0 16 16""#));
        assert!(drawing.contains(r#"aria-hidden="true""#));
        for forbidden in [
            "<script",
            "href=",
            "http:",
            "https:",
            "onload",
            "javascript:",
        ] {
            assert!(
                !drawing.to_ascii_lowercase().contains(forbidden),
                "icon {index} contains {forbidden}"
            );
        }
    }
}

#[test]
fn page_icons_depend_on_fixed_route_names_not_path_text() {
    for (path, expected) in [
        ("admin/system/admin/sshkeys", 14),
        ("admin/system/admin/password", 14),
        ("admin/system/admin/repokeys", 14),
        ("admin/system/package-manager", 15),
        ("admin/system/flash", 16),
        ("admin/system/mounts", 16),
        ("admin/system/startup", 16),
        ("admin/system/reboot", 17),
        ("admin/system/admin/uhttpd", 18),
        ("admin/system/admin/dropbear", 18),
        ("admin/network/firewall/forwards", 27),
        ("admin/network/firewall/snats", 20),
        ("admin/network/dhcp", 1),
        ("admin/network/network", 21),
        ("admin/system/system", 23),
        ("admin/network/switch", 1),
        ("admin/status/nftables", 5),
        ("admin/network/firewall/zones", 25),
        ("admin/network/firewall/ipsets", 5),
        ("admin/status/routes", 19),
        ("admin/status/routesj", 19),
        ("admin/network/firewall/rules", 19),
        ("admin/network/dns", 26),
        ("admin/system/crontab", 24),
        ("admin/status/unknown", 7),
    ] {
        assert_eq!(page_icon(path), icon(expected), "wrong icon for {path}");
    }
    let hostile = page_icon("admin/system/<script>alert('x')</script>");
    assert_eq!(hostile, icon(7));
    assert!(!hostile.contains("script"));
}

#[test]
fn labels_follow_the_catalog_language_prefix() {
    for language in ["zh-cn", "zh-Hant", "zh_CN"] {
        with_page(language, "router", |page| {
            assert_eq!(page.label("Network", "网络接口"), "网络接口");
        });
    }
    for language in ["en", "fr", "pt-br", ""] {
        with_page(language, "router", |page| {
            assert_eq!(page.label("Network", "网络接口"), "Network");
        });
    }
}

#[test]
fn theme_control_has_an_explicit_native_button_label_in_both_languages() {
    with_page("en", "router", |page| {
        let button = page.theme_button();
        assert!(button.starts_with(r#"<button id="mode" type="button""#));
        assert!(button.contains(r#"aria-label="Toggle light and dark mode""#));
        assert!(button.contains(r#"title="Toggle light and dark mode""#));
        assert!(button.contains(r#"aria-hidden="true""#));
    });
    with_page("zh-cn", "router", |page| {
        let button = page.theme_button();
        assert!(button.contains(r#"aria-label="切换明暗主题""#));
        assert!(button.contains(r#"title="切换明暗主题""#));
    });
}

#[test]
fn navigation_text_and_attribute_escaping_covers_metacharacters() {
    assert_eq!(
        escape(r#"<img src=x onerror="alert('x')">&'"#),
        "&lt;img src=x onerror=&quot;alert(&#39;x&#39;)&quot;&gt;&amp;&#39;"
    );
    with_page("language-that-is-not-installed", "router", |page| {
        assert_eq!(
            page.t(r#"<a title='&'>"#),
            "&lt;a title=&#39;&amp;&#39;&gt;"
        );
    });
}

#[test]
fn navigation_renders_only_linkable_actions_and_exact_logout() {
    with_page("en", "router", |page| {
        let entries = menu_entries([
            (
                "admin/status/overview",
                entry("Overview fixture", Some("template"), 0),
            ),
            (
                "admin/status/routes",
                entry("Routes fixture", Some("view"), 1),
            ),
            (
                "admin/status/alias",
                entry("Alias fixture", Some("alias"), 2),
            ),
            (
                "admin/status/first",
                entry("Firstchild fixture", Some("firstchild"), 3),
            ),
            ("admin/status/call", entry("Call fixture", Some("call"), 4)),
            (
                "admin/status/function",
                entry("Function fixture", Some("function"), 5),
            ),
            (
                "admin/system/backdoor",
                entry("Backdoor fixture", Some("function"), 6),
            ),
            (
                "admin/logout",
                entry("Log out fixture", Some("function"), 7),
            ),
            ("admin/status/empty", entry("Empty fixture", None, 8)),
        ]);
        let menu = crate::menu::fixture(&entries, None);
        let html = render(page, &menu, "admin/status/overview");
        for expected in [
            "Overview fixture",
            "Routes fixture",
            "Log out fixture",
            "/cgi-bin/luci/admin/status/overview",
            "/cgi-bin/luci/admin/status/routes",
            "/cgi-bin/luci/admin/logout",
        ] {
            assert!(
                html.contains(expected),
                "missing allowed action: {expected}"
            );
        }
        for excluded in [
            "Alias fixture",
            "Firstchild fixture",
            "Call fixture",
            "Function fixture",
            "Backdoor fixture",
            "Empty fixture",
            "/cgi-bin/luci/admin/status/alias",
            "/cgi-bin/luci/admin/status/first",
            "/cgi-bin/luci/admin/status/call",
            "/cgi-bin/luci/admin/status/function",
            "/cgi-bin/luci/admin/system/backdoor",
            "/cgi-bin/luci/admin/status/empty",
        ] {
            assert!(
                !html.contains(excluded),
                "rendered non-navigation action: {excluded}"
            );
        }
    });
}

#[test]
fn console_uses_only_authorized_shortcuts_and_keeps_logout_out_of_search() {
    let entries = menu_entries([
        ("admin/status/overview", entry("Overview", Some("view"), 0)),
        (
            "admin/network/dns",
            guarded(entry("Resolver & \"LAN\"", Some("view"), 1), "reader"),
        ),
        (
            "admin/network/wireless",
            guarded(entry("Radio", Some("view"), 2), "operator"),
        ),
        ("admin/logout", entry("Sign out", Some("function"), 3)),
    ]);
    let menu = crate::menu::fixture(&entries, Some(&reader_acl()));
    with_page("en", "router", |page| {
        let html = render(page, &menu, "admin/network/dns");
        let (_, dialogs) = html.split_once(r#"<dialog id="console""#).unwrap();
        let (console, search) = dialogs.split_once(r#"<dialog id="palette""#).unwrap();
        assert!(console.contains(r#"id="sign-out" href="/cgi-bin/luci/admin/logout""#));
        assert!(!search.contains("/admin/logout"));
        assert!(
            search.contains(
                r#"data-console="network" data-landing="Resolver &amp; &quot;LAN&quot;""#
            )
        );
        for (slot, count) in [("topology", 1), ("access", 1), ("system", 3)] {
            assert_eq!(
                search.matches(&format!(r#"data-console="{slot}""#)).count(),
                count
            );
        }
        assert!(!html.contains(r#"data-console="radio""#));
        assert!(!html.contains("/admin/network/wireless"));
    });
}

#[test]
fn mobile_pairs_require_both_authorized_pages() {
    with_page("en", "router", |page| {
        let acl = reader_acl();
        for (first, other) in [
            ("admin/status/processes", "admin/network/diagnostics"),
            ("admin/status/channel_analysis", "admin/network/wireless"),
        ] {
            for (grant, paired) in [("reader", true), ("operator", false)] {
                let entries = menu_entries([
                    (first, entry("First", Some("view"), 0)),
                    (other, guarded(entry("Second", Some("view"), 1), grant)),
                ]);
                let menu = crate::menu::fixture(&entries, Some(&acl));
                let html = render(page, &menu, first);
                assert_eq!(html.contains(r#"id="modules" data-paired"#), paired);
                assert_eq!(html.contains(other), paired);
                if paired {
                    assert!(render(page, &menu, other).contains(r#"id="modules" data-paired"#));
                }
            }
        }
    });
}

#[test]
fn navigation_filters_denied_nodes_and_keeps_read_only_entries() {
    let acl = reader_acl();
    let entries = menu_entries([
        (
            "admin/status/overview",
            entry("Overview fixture", Some("view"), 0),
        ),
        (
            "admin/status/reader",
            guarded(entry("Read only fixture", Some("view"), 1), "reader"),
        ),
        (
            "admin/status/denied",
            guarded(entry("Denied fixture", Some("view"), 2), "operator"),
        ),
        (
            "admin/hidden",
            guarded(entry("Hidden parent fixture", Some("view"), 3), "operator"),
        ),
        (
            "admin/hidden/visible",
            guarded(entry("Leaked child fixture", Some("view"), 4), "reader"),
        ),
    ]);
    let menu = crate::menu::fixture(&entries, Some(&acl));
    assert!(
        menu.resolve("admin/status/reader", true)
            .is_some_and(|r| r.allowed)
    );
    assert!(!menu.resolve("admin/status/reader", true).unwrap().writable);
    assert!(!menu.resolve("admin/hidden/visible", true).unwrap().allowed);

    with_page("en", "router", |page| {
        let html = render(page, &menu, "admin/status/overview");
        assert!(html.contains("Overview fixture"));
        assert!(html.contains("Read only fixture"));
        for denied in [
            "Denied fixture",
            "Hidden parent fixture",
            "Leaked child fixture",
            "/cgi-bin/luci/admin/status/denied",
            "/cgi-bin/luci/admin/hidden",
        ] {
            assert!(!html.contains(denied), "rendered denied node: {denied}");
        }
    });
}

#[test]
fn navigation_keeps_a_shell_for_missing_menus_and_uses_the_first_group_entry() {
    with_page("en", "router", |page| {
        let empty = crate::menu::fixture(&[], None);
        let html = render(page, &empty, "admin/status/overview");
        assert!(html.contains(r#"<nav id="rail""#));
        assert!(html.contains(r#"<dialog id="palette""#));
        assert!(!html.contains(r#"/cgi-bin/luci/admin/"#));
        assert!(!html.contains("aria-current"));
        assert!(!html.contains(r#"id="sections""#));

        let partial_entries = menu_entries([(
            "admin/network/routes",
            entry("Routes fixture", Some("view"), 0),
        )]);
        let partial = crate::menu::fixture(&partial_entries, None);
        let html = render(page, &partial, "admin/network/routes");
        assert!(html.contains(r#"aria-label="Network""#));
        assert!(html.contains(r#"href="/cgi-bin/luci/admin/network/routes""#));
        assert!(!html.contains("/cgi-bin/luci/admin/network/network"));
        assert!(!html.contains("?view=topology"));
    });
}

#[test]
fn navigation_marks_only_an_exact_authorized_path_as_current() {
    let entries = menu_entries([(
        "admin/system/system",
        entry("System fixture", Some("view"), 0),
    )]);
    let menu = crate::menu::fixture(&entries, None);
    with_page("en", "router", |page| {
        let missing = render(page, &menu, "admin/system/not-installed");
        assert!(!missing.contains("aria-current"));
        assert!(!missing.contains(r#"id="sections""#));

        let exact = render(page, &menu, "admin/system/system");
        assert!(exact.contains(r#"id="sections""#));
        assert!(exact.contains(r#"aria-current="page""#));
        assert!(exact.contains(r#"aria-current="true""#));
    });
}

#[test]
fn console_views_require_an_exact_authorized_overview_link() {
    let entries = menu_entries([
        (
            "admin/status/overview",
            entry("Overview fixture", Some("template"), 0),
        ),
        (
            "admin/status/overview/custom",
            entry("Custom overview fixture", Some("view"), 1),
        ),
        (
            "admin/status/routes",
            entry("Routes fixture", Some("view"), 2),
        ),
    ]);
    let menu = crate::menu::fixture(&entries, None);
    with_page("en", "router", |page| {
        let html = render(page, &menu, "admin/status/overview");
        assert!(!html.contains("view=details"));
        for expected in [
            r#"href="/cgi-bin/luci/admin/status/overview?view=topology""#,
            r#"href="/cgi-bin/luci/admin/status/overview?view=clients""#,
            r#"data-deck-view="hardware""#,
            r#"data-deck-view="timeline""#,
            r#"data-deck-tab="radio""#,
        ] {
            assert!(html.contains(expected), "missing view: {expected}");
        }
    });

    let only_nested_entries = menu_entries([
        (
            "admin/status/overview",
            entry("Overview parent fixture", Some("firstchild"), 0),
        ),
        (
            "admin/status/overview/custom",
            entry("Custom overview fixture", Some("view"), 1),
        ),
        (
            "admin/status/routes",
            entry("Routes fixture", Some("view"), 2),
        ),
    ]);
    let only_nested = crate::menu::fixture(&only_nested_entries, None);
    with_page("en", "router", |page| {
        let html = render(page, &only_nested, "admin/status/overview/custom");
        assert!(html.contains("Custom overview fixture"));
        assert!(!html.contains("?view=topology"));
        assert!(!html.contains("data-deck-view"));
    });

    let acl = reader_acl();
    let denied_entries = menu_entries([
        (
            "admin/status/overview",
            guarded(entry("Overview fixture", Some("template"), 0), "operator"),
        ),
        (
            "admin/status/overview/custom",
            guarded(entry("Custom overview fixture", Some("view"), 1), "reader"),
        ),
        (
            "admin/status/routes",
            entry("Routes fixture", Some("view"), 2),
        ),
    ]);
    let denied = crate::menu::fixture(&denied_entries, Some(&acl));
    with_page("en", "router", |page| {
        let html = render(page, &denied, "admin/status/overview/custom");
        assert!(!html.contains("Overview fixture"));
        assert!(!html.contains("Custom overview fixture"));
        assert!(!html.contains("?view=topology"));
        assert!(!html.contains("data-deck-view"));
    });
}

#[test]
fn navigation_output_escapes_menu_captions_paths_and_host() {
    let entries = menu_entries([
        (
            "admin/status/overview",
            entry("Overview fixture", Some("view"), 0),
        ),
        (
            "admin/status/x&y\"z",
            entry("R&D <img src=x onerror=\"alert('x')\">", Some("view"), 1),
        ),
    ]);
    let menu = crate::menu::fixture(&entries, None);
    with_page("zz-ZZ-not-installed", "<host>&\"'", |page| {
        let html = render(page, &menu, "admin/status/overview");
        assert!(html.contains("R&amp;D &lt;img src=x onerror=&quot;alert(&#39;x&#39;)&quot;&gt;"));
        assert!(html.contains("href=\"/cgi-bin/luci/admin/status/x&amp;y&quot;z\""));
        assert!(html.contains("&lt;host&gt;&amp;&quot;&#39;"));
        assert!(!html.contains("<img"));
        assert!(!html.contains("<host>"));
    });
}

#[test]
fn navigation_shell_uses_the_selected_language() {
    let entries = menu_entries([(
        "admin/status/overview",
        entry("Overview fixture", Some("view"), 0),
    )]);
    let menu = crate::menu::fixture(&entries, None);
    with_page("zh-cn", "router", |page| {
        let html = render(page, &menu, "admin/status/overview");
        for expected in [
            r#"aria-label="主导航""#,
            r#"aria-label="搜索""#,
            r#"aria-label="首页""#,
            ">常用模块<",
        ] {
            assert!(
                html.contains(expected),
                "missing Chinese navigation text: {expected}"
            );
        }
    });
    with_page("en", "router", |page| {
        let html = render(page, &menu, "admin/status/overview");
        for expected in [
            r#"aria-label="Main navigation""#,
            r#"aria-label="Search""#,
            r#"aria-label="Home""#,
            ">Common modules<",
        ] {
            assert!(
                html.contains(expected),
                "missing English navigation text: {expected}"
            );
        }
        assert!(!html.contains(r#"aria-label="主导航""#));
    });
}

#[test]
fn gateway_directory_is_ordered_filtered_and_keeps_original_search_labels() {
    let entries = menu_entries([
        (
            "admin/network/dns",
            entry("Resolver & hosts", Some("view"), 0),
        ),
        (
            "admin/network/network",
            guarded(entry("Interfaces", Some("view"), 1), "reader"),
        ),
        (
            "admin/network/dhcp",
            guarded(entry("Denied", Some("view"), 2), "operator"),
        ),
        ("admin/system/system", entry("Basic", Some("view"), 2)),
        ("admin/system/extra", entry("<Plugin>", Some("view"), 8)),
    ]);
    let acl = reader_acl();
    let menu = crate::menu::fixture(&entries, Some(&acl));
    with_page("zh-cn", "router & lab", |page| {
        let out = render(page, &menu, "admin/system/system");
        let (_, list) = out.split_once(r#"id="sections""#).unwrap();
        assert_eq!(list.matches("<a ").count(), 4);
        assert!(list.find("/network/network").unwrap() < list.find("/network/dns").unwrap());
        assert_eq!(list.matches("aria-current").count(), 1);
        for expected in [
            "网络与接入",
            "运维与系统",
            "固件与服务",
            "自定义 DNS",
            "&lt;Plugin&gt;",
            "OpenWrt &lt;test&gt;",
            "router &amp; lab",
            r#"title="Resolver &amp; hosts""#,
        ] {
            assert!(list.contains(expected), "{expected}");
        }
        for absent in [
            "/dhcp",
            "Denied",
            "安全与转发",
            "管理权限",
            "更多设置",
            "<Plugin>",
        ] {
            assert!(!list.contains(absent), "{absent}");
        }
        assert_eq!(out.matches(r##"href="#sections""##).count(), 2);
        assert!(out.contains(r#"title="自定义 DNS""#));
        let overview = render(page, &menu, "admin/status/overview");
        assert!(overview.contains("/admin/system/system#sections"));
        let network = render(page, &menu, "admin/network/network");
        assert!(
            network
                .split_once(r#"id="sections""#)
                .unwrap()
                .1
                .contains("/system/system")
        );
    });
}

#[test]
fn global_search_exposes_only_the_allowed_caption_and_alias() {
    let entries = menu_entries([
        (
            "admin/network/dns",
            guarded(entry("R&D resolver", Some("view"), 0), "reader"),
        ),
        (
            "admin/network/dhcp",
            guarded(entry("Hidden client editor", Some("view"), 1), "operator"),
        ),
        ("admin/logout", entry("Logout", Some("function"), 2)),
    ]);
    let acl = reader_acl();
    let menu = crate::menu::fixture(&entries, Some(&acl));
    with_page("zh-cn", "router", |page| {
        let out = render(page, &menu, "admin/network/dns");
        let (_, palette) = out.split_once(r#"id="palette""#).unwrap();
        let (search, _) = palette.split_once("</div></div>").unwrap();
        assert!(search.contains(r#"role="combobox""#));
        assert!(search.contains(r#"title="自定义 DNS">R&amp;D resolver</a>"#));
        for hidden in [
            "/admin/logout",
            "/admin/network/dhcp",
            "Hidden client editor",
            "局域网与 DHCP",
        ] {
            assert!(!search.contains(hidden));
        }
    });
}
