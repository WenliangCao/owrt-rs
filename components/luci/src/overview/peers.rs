//! Topology and client views over the same authenticated overview snapshot.
//! A lease is a DHCP fact, never an online probe. Edges only show reported
//! network membership, a DHCP interface name, or the interface whose IPv4
//! subnet holds the leased address; no port is guessed.

use super::leases::{Client, Summary as Leases};
use super::ports::PortSummary;
use super::{Page, escape, natural};
use std::collections::BTreeMap;
use std::fmt::Write as _;

#[derive(Default)]
struct Group<'a> {
    ports: Vec<&'a PortSummary>,
    clients: Vec<usize>,
}

#[derive(Default)]
struct NodeView {
    key: String,
    kind: &'static str,
    kind_label: String,
    name: String,
    subtitle: String,
    summary: String,
    status: String,
    address: String,
    mac: String,
    family: String,
    interface: String,
    speed: String,
    zones: String,
    networks: String,
    note: String,
    search: String,
    badge: String,
    state: &'static str,
    reserve: bool,
}

impl NodeView {
    fn new(kind: &'static str, kind_label: String, key: String, name: String) -> Self {
        Self {
            key: escape(&key),
            kind,
            kind_label,
            name,
            ..Self::default()
        }
    }
}

fn search(parts: &[&str]) -> String {
    escape(&parts.join(" ").to_lowercase())
}

fn port_key(name: &str) -> String {
    format!("port:{name}")
}

fn interface_key(name: &str) -> String {
    format!("interface:{name}")
}

fn client_key(client: &Client) -> String {
    let id = format!(
        "{}|{}|{}|{}|{}",
        client.family, client.interface, client.name, client.address, client.mac
    )
    .to_ascii_lowercase();
    format!("client:{id}")
}

fn client_keys(clients: &[Client]) -> Vec<String> {
    let mut seen = BTreeMap::new();
    clients
        .iter()
        .map(|client| {
            let key = client_key(client);
            let n = seen.entry(key.clone()).or_insert(0u32);
            *n += 1;
            if *n == 1 { key } else { format!("{key}#{n}") }
        })
        .collect()
}

fn speed(port: &PortSummary) -> String {
    let Some(speed) = port.speed else {
        return String::new();
    };
    match speed {
        ..1000 => format!("{speed} Mbit/s"),
        1000 => "1 GbE".into(),
        1001..1_000_000 => format!("{} GbE", speed as f64 / 1000.),
        1_000_000..1_000_000_000 => format!("{} TbE", speed as f64 / 1e6),
        _ => format!("{} PbE", speed as f64 / 1e9),
    }
}

fn port_node(page: &Page<'_>, port: &PortSummary) -> NodeView {
    let state = match port.carrier {
        Some(true) => page.t("Connected"),
        Some(false) => page.t("No link"),
        None => page.label("Unknown", "未知").to_owned(),
    };
    let zones = escape(&port.zones.join(" · "));
    let networks = escape(&port.networks.join(" · "));
    let speed = speed(port);
    let subtitle = if !zones.is_empty() {
        zones.clone()
    } else if !networks.is_empty() {
        networks.clone()
    } else {
        page.t("No reported network")
    };
    let label = page.t("Port");
    let mut node = NodeView::new(
        "port",
        label.clone(),
        port_key(&port.name),
        escape(&port.name),
    );
    node.subtitle = subtitle;
    node.status = state.clone();
    node.badge = state;
    node.state = port.state();
    node.speed = escape(&speed);
    node.zones = zones;
    node.networks = networks;
    node.note = page.t("Port membership comes from the current network configuration snapshot.");
    node.search = search(&[
        &port.name,
        &node.status,
        &node.speed,
        &node.zones,
        &node.networks,
        &label,
        "port",
    ]);
    node
}

fn client_name(page: &Page<'_>, client: &Client) -> String {
    if client.name == "-" || client.name.is_empty() {
        page.t("Unknown client")
    } else {
        escape(&client.name)
    }
}

fn client_search(page: &Page<'_>, client: &Client) -> String {
    search(&[
        &client.name,
        &client.address,
        &client.mac,
        client.family,
        &client.interface,
        &page.t("Active DHCP lease"),
        &page.t("DHCP lease"),
    ])
}

fn client_node(page: &Page<'_>, client: &Client, key: &str) -> NodeView {
    let name = client_name(page, client);
    let address = escape(&client.address);
    let mac = escape(&client.mac);
    let family = escape(client.family);
    let interface = escape(&client.interface);
    let subtitle = if !address.is_empty() {
        address.clone()
    } else if !mac.is_empty() {
        mac.clone()
    } else {
        family.clone()
    };
    let label = page.t("DHCP lease");
    let mut node = NodeView::new("client", label.clone(), key.to_owned(), name);
    node.subtitle = subtitle;
    node.status = page.t("Active DHCP lease");
    node.address = address;
    node.mac = mac;
    node.family = family.clone();
    node.interface = interface;
    node.badge = family;
    node.note = page.t("DHCP lease data does not prove the device is online.");
    node.reserve = true;
    node.search = client_search(page, client);
    node
}

fn interface_node(page: &Page<'_>, name: &str, ports: usize, clients: usize) -> NodeView {
    let summary = format!(
        "{}: {ports} · {}: {clients}",
        page.t("Ports"),
        page.t("Leases")
    );
    let label = page.t("Network interface");
    let mut node = NodeView::new(
        "interface",
        label.clone(),
        interface_key(name),
        escape(name),
    );
    node.subtitle = summary.clone();
    node.summary = summary;
    node.note = page.t("Interface membership is reported by the network configuration.");
    node.search = search(&[name, &node.summary, &label, "interface"]);
    node
}

fn router_node(page: &Page<'_>, ports: usize, up: usize, clients: usize) -> NodeView {
    let port_count = if ports == 0 {
        "—".to_owned()
    } else {
        ports.to_string()
    };
    let up_count = if ports == 0 {
        "—".to_owned()
    } else {
        up.to_string()
    };
    let summary = format!(
        "{}: {port_count} · {}: {up_count} · {}: {clients}",
        page.t("Ports"),
        page.t("Link up"),
        page.t("Clients")
    );
    let label = page.t("Router");
    let mut node = NodeView::new("router", label.clone(), "router".into(), label);
    node.subtitle = summary.clone();
    node.summary = summary;
    node.note = page.t("Values come from current network and DHCP snapshots.");
    node.search = search(&[&node.name, &node.summary, "router"]);
    node
}

fn node_button(node: &NodeView, leaf: bool) -> String {
    let leaf = if leaf { " data-peer-leaf" } else { "" };
    let reserve = if node.reserve {
        r#" data-peer-reserve="true""#
    } else {
        ""
    };
    format!(
        r#"<button type="button" class="hl-topology-node hl-node-{kind}" data-peer-node data-peer-key="{key}" data-peer-focus="node:{key}" data-peer-kind="{kind}" data-peer-kind-label="{kind_label}" data-peer-name="{name}" data-peer-subtitle="{subtitle}" data-peer-summary="{summary}" data-peer-status="{status}" data-peer-address="{address}" data-peer-mac="{mac}" data-peer-family="{family}" data-peer-interface="{interface}" data-peer-speed="{speed}" data-peer-zones="{zones}" data-peer-networks="{networks}" data-peer-note="{note}" data-peer-search="{search}" data-peer-state="{state}"{reserve}{leaf} aria-haspopup="dialog" aria-controls="peers-drawer" aria-expanded="false"><span class="hl-node-glyph" aria-hidden="true"></span><span class="hl-node-copy"><strong>{name}</strong><small>{subtitle}</small></span>{badge}</button>"#,
        key = node.key,
        kind = node.kind,
        kind_label = node.kind_label,
        name = node.name,
        subtitle = node.subtitle,
        summary = node.summary,
        status = node.status,
        address = node.address,
        mac = node.mac,
        family = node.family,
        interface = node.interface,
        speed = node.speed,
        zones = node.zones,
        networks = node.networks,
        note = node.note,
        search = node.search,
        state = node.state,
        badge = if node.badge.is_empty() {
            String::new()
        } else {
            format!(r#"<span class="hl-node-badge">{}</span>"#, node.badge)
        },
    )
}

fn branch_toggle(page: &Page<'_>, name: &str) -> String {
    let focus = escape(&format!("toggle:{name}"));
    let collapse = page.t("Collapse");
    let expand = page.t("Expand");
    format!(
        r#"<button type="button" class="hl-branch-toggle" data-topology-toggle data-peer-focus="{focus}" aria-expanded="true" aria-label="{collapse}" data-peer-collapse-label="{collapse}" data-peer-expand-label="{expand}"><span aria-hidden="true"></span></button>"#
    )
}

fn topology_controls(page: &Page<'_>) -> String {
    format!(
        r#"<div class="hl-topology-controls" role="group" aria-label="{}"><button type="button" data-topology-zoom="reset" data-peer-focus="zoom-reset" aria-label="{}">1:1</button><button type="button" data-topology-zoom="in" data-peer-focus="zoom-in" aria-label="{}">+</button><button type="button" data-topology-zoom="out" data-peer-focus="zoom-out" aria-label="{}">−</button></div>"#,
        page.t("Topology"),
        page.t("Reset view"),
        page.t("Zoom in"),
        page.t("Zoom out"),
    )
}

fn topology_sidebar(page: &Page<'_>, ports: &[PortSummary], leases: &Leases, up: usize) -> String {
    let port_count = if ports.is_empty() {
        "—".to_owned()
    } else {
        ports.len().to_string()
    };
    let up_count = if ports.is_empty() {
        "—".to_owned()
    } else {
        up.to_string()
    };
    let port_leaves = ports
        .iter()
        .map(|port| port.networks.len().max(1))
        .sum::<usize>();
    let port_filter = if ports.is_empty() {
        "—".to_owned()
    } else {
        port_leaves.to_string()
    };
    let total = port_leaves + leases.all.len();
    format!(
        r#"<aside class="hl-peer-sidebar" aria-label="{label}">
<label class="hl-peer-search"><span class="hl-sr-only">{search_label}</span><input type="search" data-peer-search="topology" data-peer-focus="topology-search" placeholder="{placeholder}" autocomplete="off"></label>
<p class="hl-peer-sidebar-title">{filters}</p>
<div class="hl-peer-filter-list" role="group" aria-label="{filters}"><button type="button" data-peer-filter="all" data-peer-focus="filter-topology-all" aria-pressed="true"><span>{all}</span><strong>{total}</strong></button><button type="button" data-peer-filter="port" data-peer-focus="filter-topology-port" aria-pressed="false"><span>{ports_label}</span><strong>{port_filter}</strong></button><button type="button" data-peer-filter="client" data-peer-focus="filter-topology-client" aria-pressed="false"><span>{clients_label}</span><strong>{client_count}</strong></button></div>
<dl class="hl-peer-stats"><div><dt>{physical}</dt><dd>{port_count}</dd></div><div><dt>{link_up}</dt><dd>{up}</dd></div><div><dt>{active_leases}</dt><dd>{lease_count}</dd></div><div><dt>{visible}</dt><dd data-topology-visible>{total}</dd></div></dl>
<details class="hl-peer-help" data-peer-fold="topology-legend" open><summary data-peer-focus="fold-topology-legend">{legend}</summary><p>{membership}</p><p>{lease_note}</p></details>
</aside>"#,
        label = page.t("Topology filters"),
        search_label = page.t("Search devices, ports or IP"),
        placeholder = page.t("Search devices, ports or IP"),
        filters = page.t("Topology filters"),
        all = page.t("All"),
        ports_label = page.t("Ports"),
        clients_label = page.t("Clients"),
        client_count = leases.all.len(),
        physical = page.t("Physical ports"),
        port_count = port_count,
        port_filter = port_filter,
        link_up = page.t("Link up"),
        up = up_count,
        active_leases = page.t("Active DHCP leases"),
        lease_count = leases.active,
        visible = page.t("Visible"),
        total = total,
        legend = page.t("Legend"),
        membership = page.t("Edges show reported interface membership. Clients without a reported interface are placed by their IPv4 subnet. No physical client attachment or online status is inferred."),
        lease_note = page.t("DHCP leases do not prove a device is online."),
    )
}

fn render_topology(
    page: &Page<'_>,
    ports: &[PortSummary],
    leases: &Leases,
    keys: &[String],
) -> String {
    let up = ports
        .iter()
        .filter(|port| port.carrier == Some(true))
        .count();
    let mut out = String::from(
        r#"<section id="topology" class="hl-peers-panel" data-peers-panel="topology"><div class="hl-topology-layout">"#,
    );
    out.push_str(&topology_sidebar(page, ports, leases, up));
    out.push_str(r#"<div class="hl-topology-main">"#);
    let has_data = !ports.is_empty() || !leases.all.is_empty();
    if !has_data {
        let _ = write!(
            out,
            r#"<div class="hl-topology-scroll" data-peer-scroll="topology"><p class="hl-peer-empty">{}</p></div>"#,
            page.t("No topology data available")
        );
        out.push_str("</div></section>");
        return out;
    }
    let mut groups: BTreeMap<&str, Group<'_>> = BTreeMap::new();
    for port in ports {
        for interface in &port.networks {
            let group = groups.entry(interface.as_str()).or_default();
            if !group
                .ports
                .iter()
                .any(|existing| std::ptr::eq(*existing, port))
            {
                group.ports.push(port);
            }
        }
    }
    for (index, client) in leases.all.iter().enumerate() {
        if !client.interface.is_empty() {
            groups
                .entry(client.interface.as_str())
                .or_default()
                .clients
                .push(index);
        }
    }
    let mut names: Vec<_> = groups.keys().copied().collect();
    names.sort_by(|a, b| natural(a, b));
    let mut branches = String::new();
    for name in names {
        let Some(group) = groups.get(name) else {
            continue;
        };
        let mut children = String::new();
        for port in &group.ports {
            children.push_str(&node_button(&port_node(page, port), true));
        }
        for &index in &group.clients {
            children.push_str(&node_button(
                &client_node(page, &leases.all[index], &keys[index]),
                true,
            ));
        }
        let interface = interface_node(page, name, group.ports.len(), group.clients.len());
        let branch_search = interface.search.clone();
        let fold = escape(&format!("branch:{name}"));
        let toggle = branch_toggle(page, name);
        let _ = write!(
            branches,
            r#"<section class="hl-topology-branch" data-topology-branch data-peer-branch-fold="{fold}" data-peer-interface="{name}" data-search="{search}"><div class="hl-topology-branch-head">{toggle}{interface}</div><div class="hl-topology-children">{children}</div></section>"#,
            fold = fold,
            name = escape(name),
            search = branch_search,
            toggle = toggle,
            interface = node_button(&interface, false),
        );
    }
    let mut unassigned = String::new();
    for port in ports.iter().filter(|port| port.networks.is_empty()) {
        unassigned.push_str(&node_button(&port_node(page, port), true));
    }
    for (index, client) in leases
        .all
        .iter()
        .enumerate()
        .filter(|(_, client)| client.interface.is_empty())
    {
        unassigned.push_str(&node_button(&client_node(page, client, &keys[index]), true));
    }
    if !unassigned.is_empty() {
        let label = page.t("No interface reported");
        let branch_search = search(&[&label]);
        let fold = escape("branch:no-interface");
        let toggle = branch_toggle(page, "no-interface");
        let _ = write!(
            branches,
            r#"<section class="hl-topology-branch standalone" data-topology-branch data-peer-branch-fold="{fold}" data-search="{search}"><div class="hl-topology-branch-head">{toggle}<div class="hl-topology-group-label">{label}</div></div><div class="hl-topology-children">{unassigned}</div></section>"#,
            fold = fold,
            search = branch_search,
            toggle = toggle,
            label = label,
            unassigned = unassigned,
        );
    }
    let router = router_node(page, ports.len(), up, leases.all.len());
    let _ = write!(
        out,
        r#"<div class="hl-topology-scroll" data-peer-scroll="topology"><div class="hl-topology-canvas" data-topology-canvas>{router}<div class="hl-topology-branches">{branches}</div></div><p class="hl-peer-empty" data-topology-empty hidden>{no_match}</p></div>{controls}"#,
        router = node_button(&router, false),
        no_match = page.t("No matching topology nodes"),
        controls = topology_controls(page),
    );
    out.push_str("</div></section>");
    out
}

fn client_panel(page: &Page<'_>, leases: &Leases, keys: &[String]) -> String {
    let count = leases.all.len();
    let has_clients = count > 0;
    let v4 = leases
        .all
        .iter()
        .filter(|client| client.family == "DHCPv4")
        .count();
    let v6 = count - v4;
    let mut out = format!(
        r#"<section id="clients" class="hl-peers-panel" data-peers-panel="clients" hidden><div class="hl-clients-toolbar"><div class="hl-peer-segment" role="group" aria-label="{filters}"><button type="button" data-client-filter="all" data-peer-focus="filter-clients-all" aria-pressed="true"><span>{all}</span><strong>{count}</strong></button><button type="button" data-client-filter="v4" data-peer-focus="filter-clients-v4" aria-pressed="false"><span>DHCPv4</span><strong>{v4}</strong></button><button type="button" data-client-filter="v6" data-peer-focus="filter-clients-v6" aria-pressed="false"><span>DHCPv6</span><strong>{v6}</strong></button></div><label class="hl-peer-search"><span class="hl-sr-only">{search_label}</span><input type="search" data-peer-search="clients" data-peer-focus="clients-search" placeholder="{placeholder}" autocomplete="off"></label><span class="hl-client-count"><strong data-client-visible>{count}</strong> {clients}</span>"#,
        search_label = page.t("Search device, IP or MAC"),
        placeholder = page.t("Search device, IP or MAC"),
        filters = page.t("Client filters"),
        all = page.t("All"),
        v4 = v4,
        v6 = v6,
        clients = page.t("Clients"),
    );
    if has_clients {
        let _ = write!(
            out,
            r##"<a class="hl-peer-link" data-peer-focus="clients-dhcp-link" href="/cgi-bin/luci/admin/status/overview#dhcp-leases">{}</a>"##,
            page.t("DHCP leases")
        );
    }
    out.push_str(
        r#"</div><div class="hl-clients-scroll"><table class="hl-client-table"><thead><tr>"#,
    );
    for heading in ["Device", "IP address", "MAC address", "Lease", "Interface"] {
        let _ = write!(out, r#"<th scope="col">{}</th>"#, page.t(heading));
    }
    out.push_str("</tr></thead><tbody>");
    for (client, key) in leases.all.iter().zip(keys) {
        let key = escape(key);
        let name = client_name(page, client);
        let address = escape(&client.address);
        let mac = escape(&client.mac);
        let family = escape(client.family);
        let interface = escape(&client.interface);
        let node_search = client_search(page, client);
        let _ = write!(
            out,
            r#"<tr data-peer-row data-peer-key="{key}" data-peer-family="{family}" data-peer-search="{search}"><td data-label="{device}"><button type="button" class="hl-client-open" data-peer-open data-peer-focus="open:{key}" aria-haspopup="dialog" aria-controls="peers-drawer" aria-expanded="false"><span class="hl-node-glyph" aria-hidden="true"></span><span class="hl-client-copy"><strong>{name}</strong><small>{family}</small></span></button></td><td data-label="{ip}">{address}</td><td data-label="{mac_label}">{mac}</td><td data-label="{lease}"><span class="hl-lease-badge">{family}</span></td><td data-label="{interface_label}">{interface}</td></tr>"#,
            key = key,
            family = family,
            search = node_search,
            device = page.t("Device"),
            name = name,
            address = address,
            mac = mac,
            mac_label = page.t("MAC address"),
            lease = page.t("Lease"),
            interface_label = page.t("Interface"),
            ip = page.t("IP address"),
            interface = interface,
        );
    }
    out.push_str("</tbody></table></div>");
    let _ = write!(
        out,
        r#"<p class="hl-peer-empty" data-client-no-data{no_data_hidden}>{no_data}</p><p class="hl-peer-empty" data-client-no-results hidden>{no_results}</p>"#,
        no_data_hidden = if has_clients { " hidden" } else { "" },
        no_data = page.t("No active DHCP leases"),
        no_results = page.t("No matching clients"),
    );
    out.push_str("</section>");
    out
}

fn drawer(page: &Page<'_>, has_leases: bool) -> String {
    let mut out = String::from(
        r#"<div class="hl-peer-scrim" data-peer-close hidden></div><aside class="hl-peer-drawer" id="peers-drawer" data-peer-drawer role="dialog" aria-modal="true" aria-labelledby="peers-drawer-title" hidden><header><div><p class="hl-overline" data-peer-drawer-kind></p><h3 id="peers-drawer-title" data-peer-drawer-title></h3></div><button type="button" class="hl-peer-close" data-peer-close data-peer-focus="drawer-close" aria-label=""#,
    );
    out.push_str(&page.t("Close"));
    out.push_str(r#""><span aria-hidden="true">×</span></button></header><div class="hl-peer-drawer-body" data-peer-scroll="drawer"><p class="hl-peer-drawer-subtitle" data-peer-drawer-subtitle></p><dl class="hl-peer-details">"#);
    for (key, label) in [
        ("summary", "Summary"),
        ("status", "Status"),
        ("address", "IP address"),
        ("mac", "MAC address"),
        ("family", "Lease"),
        ("interface", "DHCP interface"),
        ("speed", "Speed"),
        ("zones", "Zones"),
        ("networks", "Networks"),
    ] {
        let _ = write!(
            out,
            r#"<div data-peer-detail="{key}" hidden><dt>{}</dt><dd></dd></div>"#,
            page.t(label)
        );
    }
    out.push_str(r#"</dl><p class="hl-peer-drawer-note" data-peer-drawer-note></p>"#);
    if has_leases {
        let _ = write!(
            out,
            r##"<a class="hl-peer-reserve" href="/cgi-bin/luci/admin/status/overview#dhcp-leases" data-peer-reserve-link data-peer-focus="drawer-reserve">{}</a>"##,
            page.t("Open DHCP leases")
        );
    }
    out.push_str("</div></aside>");
    out
}

pub fn render(page: &Page<'_>, ports: &[PortSummary], leases: &Leases) -> String {
    let keys = client_keys(&leases.all);
    let mut out = String::from(r#"<section class="hl-peers" data-peers>"#);
    out.push_str(&render_topology(page, ports, leases, &keys));
    out.push_str(&client_panel(page, leases, &keys));
    out.push_str(&drawer(page, !leases.all.is_empty()));
    out.push_str("</section>");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{config::Theme, i18n::Catalog};

    fn render_for_test(ports: &[PortSummary], leases: &Leases) -> String {
        let catalog = Catalog::read("en".into());
        let page = Page {
            requested_path: "admin/status/overview",
            lang: &catalog,
            theme: Theme::Auto,
            host: "router",
            recovery: false,
        };
        render(&page, ports, leases)
    }

    #[test]
    fn only_an_exact_dhcp_interface_places_a_lease_under_that_branch() {
        let port = PortSummary {
            name: "lan1".into(),
            carrier: Some(true),
            speed: Some(1000),
            zones: vec!["lan".into()],
            networks: vec!["lan".into()],
        };
        let leases = Leases {
            active: 1,
            all: vec![Client {
                name: "laptop".into(),
                address: "192.0.2.5".into(),
                mac: "AA:BB".into(),
                family: "DHCPv4",
                interface: "guest".into(),
            }],
        };
        let html = render_for_test(&[port], &leases);
        let key = format!(r#"data-peer-key="{}""#, escape(&client_key(&leases.all[0])));
        let branch = |name: &str| {
            let needle = format!(r#"data-peer-interface="{name}""#);
            let start = html.find(&needle).unwrap();
            let end = html[start..].find("</section>").unwrap() + start;
            &html[start..end]
        };
        let lan = branch("lan");
        assert!(lan.contains(r#"data-peer-key="port:lan1""#));
        assert!(!lan.contains(&key));
        let guest = branch("guest");
        assert!(guest.contains(&key));
        assert!(!guest.contains(r#"data-peer-key="port:lan1""#));
    }

    #[test]
    fn missing_ports_are_unknown_and_missing_dhcp_has_no_dead_link() {
        let empty = render_for_test(&[], &Leases::default());
        assert!(empty.contains("No topology data available"));
        assert!(empty.contains("<dt>Physical ports</dt><dd>—</dd>"));
        assert!(empty.contains("<dt>Link up</dt><dd>—</dd>"));
        assert!(!empty.contains(r##"href="/cgi-bin/luci/admin/status/overview#dhcp-leases""##));

        let leases = Leases {
            active: 1,
            all: vec![Client {
                name: "laptop".into(),
                address: "192.0.2.5".into(),
                mac: "AA:BB".into(),
                family: "DHCPv4",
                interface: "guest".into(),
            }],
        };
        let clients = render_for_test(&[], &leases);
        assert!(clients.contains("Ports: — · Link up: — · Clients: 1"));
        assert!(clients.contains(r##"href="/cgi-bin/luci/admin/status/overview#dhcp-leases""##));
    }

    #[test]
    fn identical_visible_leases_still_get_distinct_drawer_keys() {
        let client = Client {
            name: "-".into(),
            address: String::new(),
            mac: String::new(),
            family: "DHCPv6",
            interface: String::new(),
        };
        let keys = client_keys(&[client.clone(), client]);
        assert_eq!(keys.len(), 2);
        assert_ne!(keys[0], keys[1]);
    }

    #[test]
    fn all_filter_keeps_unreported_interface_branch_visible() {
        let leases = Leases {
            active: 1,
            all: vec![Client {
                name: "laptop".into(),
                address: "192.0.2.5".into(),
                mac: "AA:BB".into(),
                family: "DHCPv4",
                interface: String::new(),
            }],
        };
        let html = render_for_test(&[], &leases);
        assert!(!html.contains("data-peers-tab"));
        assert!(html.contains(
            r#"data-peer-filter="all" data-peer-focus="filter-topology-all" aria-pressed="true""#
        ));
        assert!(html.contains(r#"class="hl-topology-branch standalone""#));
        assert!(html.contains(r#"data-peer-branch-fold="branch:no-interface""#));
        assert!(html.contains(" data-topology-toggle "));
        assert!(html.contains(r#"data-topology-zoom="reset""#));
        assert!(!include_str!("../peers.css").contains("standalone .hl-topology-children"));
        let key = format!(r#"data-peer-key="{}""#, escape(&client_key(&leases.all[0])));
        assert!(html.contains(&key));
    }
}
