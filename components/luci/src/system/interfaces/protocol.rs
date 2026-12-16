//! Use the actual handler set. Device ownership differs between a
//! floating PPP link, a PPPoE lower device, and an ordinary interface.
use super::super::{
    check::interfaces::{list_address, prefix, subnet},
    values,
};
use super::{
    Json, Status, devices, display, escape,
    form::{
        Control::{self, *},
        Field, Form, Options, field,
    },
    state::{Interface, Protocol},
    text,
};
use std::fmt::Write as _;

pub(super) fn devices_for(f: &Form, id: &str, value: Option<&str>) -> Options {
    let mut options = Options::new();
    let mut add = |name: &str, absent: bool| {
        options.push((
            name.to_owned(),
            display::choice(f.page, f.live, &f.cfg.network, name, absent),
        ));
    };
    for dev in devices::list(f.cfg, f.live)
        .into_iter()
        .filter(|dev| dev.present)
    {
        add(&dev.name, false)
    }
    for net in f
        .live
        .interfaces(&f.cfg.network)
        .into_iter()
        .filter(|n| n.name != id)
    {
        add(&format!("@{}", net.name), false);
    }
    if let Some(name) =
        value.filter(|name| !name.is_empty() && !options.iter().any(|(v, _)| v == name))
    {
        options.push((
            name.to_owned(),
            display::choice(f.page, f.live, &f.cfg.network, name, true),
        ));
    }
    options
}

fn static_fields(f: &Form, row: &Json, fields: &mut Vec<Field>) {
    let mask = text(row, "netmask").unwrap_or_default();
    let addresses = values(row, "ipaddr");
    let hint = subnet(&addresses, mask);
    let broadcast = hint
        .broadcast
        .map(|addr| addr.to_string())
        .unwrap_or_default();
    if matches!(row.get("ipaddr"), Some(Json::Array(_)))
        || text(row, "ipaddr").is_some_and(list_address)
    {
        fields
            .push(field("ipaddr", "IPv4 address", List).hint(f.page.lang.tr("Add IPv4 address…")));
    } else {
        let cidr = if mask.is_empty() {
            Some(32)
        } else {
            prefix(mask)
        };
        fields.push(field("ipaddr", "IPv4 address", Address(cidr)));
        let common = ["255.255.255.0", "255.255.0.0", "255.0.0.0"]
            .into_iter()
            .map(|v| (v.into(), v.into()))
            .collect();
        fields.push(field("netmask", "IPv4 netmask", Combo(common)));
    }
    fields.extend([
        field("gateway", "IPv4 gateway", Text),
        field("broadcast", "IPv4 broadcast", Text).hint(&broadcast),
        field("ip6addr", "IPv6 address", List).hint(f.page.lang.tr("Add IPv6 address…")),
        field("ip6gw", "IPv6 gateway", Text),
        field("ip6prefix", "IPv6 routed prefix", Text)
            .help(f.tr("Public prefix routed to this device for distribution to clients.")),
    ]);
}

fn request_prefix(f: &Form, kind: Control) -> Field {
    field("reqprefix","Request IPv6-prefix",kind).help(f.tr("Either a prefix length hint (e.g. 56) only, whereby the operator selects the prefix, or specify a prefix also (e.g. %s)").replace("%s","<code>2001:db8::/56</code>"))
}
fn no_release(f: &Form) -> Field {
    field("norelease", "Do not send a Release when restarting", Flag)
        .default("1")
        .help(f.tr("Enable to minimise the chance of prefix change after a restart"))
}

fn general(f: &Form, net: &Interface, proto: Protocol) -> Vec<Field> {
    let mut all = Vec::new();
    all.push(field(
        "_net_device",
        "Device",
        Device(devices_for(
            f,
            net.name,
            if proto == Protocol::Ppp {
                None
            } else {
                text(net.row, "device")
            },
        )),
    ));
    all.push(field("disabled", "Disable this interface", Flag));
    all.push(field("auto", "Bring up on boot", Flag).default("1"));
    match proto {
        Protocol::None => {}
        Protocol::Static => static_fields(f, net.row, &mut all),
        Protocol::Dhcp => all.push(field(
            "hostname",
            "Hostname to send when requesting DHCP",
            Combo(f.options(&[
                ("", "Send the hostname of this device"),
                ("*", "Do not send a hostname"),
            ])),
        )),
        Protocol::Dhcp6 => {
            let request = [("try", "try"), ("force", "force"), ("none", "disabled")]
                .into_iter()
                .map(|(value, key)| {
                    (
                        value.into(),
                        escape(f.page.lang.context(key, "DHCPv6 address request mode")),
                    )
                })
                .collect();
            let lengths = f.options(&[
                ("auto", "Automatic"),
                ("no", "disabled"),
                ("48", "48"),
                ("52", "52"),
                ("56", "56"),
                ("60", "60"),
                ("64", "64"),
            ]);
            all.extend([
                field("reqaddress", "Request IPv6-address", Select(request)).default("try"),
                request_prefix(f, Combo(lengths)).default("auto"),
                field("extendprefix", "Extend prefix", Flag)
                    .help(f.tr("Extend 3GPP WAN interface /64 prefix via PD to LAN (RFC 7278)")),
                no_release(f),
            ]);
        }
        Protocol::Ppp | Protocol::Pppoe => {
            if proto == Protocol::Ppp {
                all.push(field(
                    "_modem_device",
                    "Modem device",
                    if f.available.modems.is_empty() {
                        Text
                    } else {
                        Combo(f.available.modems.clone())
                    },
                ));
            }
            all.extend([
                field("username", "PAP/CHAP username", Text),
                field("password", "PAP/CHAP password", Password),
            ]);
            if proto == Protocol::Pppoe {
                for (key, title) in [
                    ("ac", "Access Concentrator"),
                    (
                        "ac_mac",
                        r#"<abbr title="Access Concentrator">AC</abbr> MAC Address"#,
                    ),
                    ("service", "Service Name"),
                ] {
                    all.push(
                        field(key, title, Text)
                            .help(f.tr("Leave empty to autodetect"))
                            .hint(f.page.lang.tr("auto")),
                    );
                }
            }
        }
    }
    all
}

fn client_id(f: &Form, v6: bool, fields: &mut Vec<Field>) {
    let mut options = f.options(&[
        ("auto", "Automatic"),
        ("global", "Default DUID"),
        ("hardware", "Hardware address"),
    ]);
    let mut help = if v6 {
        vec![
        f.tr(r#"Selects the <abbr title="DHCP Unique Identifier">DUID</abbr> to send when requesting DHCPv6."#),
        f.tr("<em>Automatic</em> uses the client ID configured below, else the default DUID of this device, else a DUID-LL derived from the MAC address of this interface."),
    ]
    } else {
        vec![
        f.tr("Selects the client identifier (DHCP option 61) to send when requesting DHCP."),
        f.tr("<em>Automatic</em> uses the client ID configured below, else the default DUID of this device, else the MAC address of this interface."),
    ]
    };
    help.push(f.tr("<em>Default DUID</em> always uses the default DUID of this device, even if a client ID is configured below."));
    if v6 {
        help.push(f.tr("<em>Hardware address</em> always uses a DUID-LL derived from the MAC address of this interface."));
    } else {
        options.push(("none".into(), f.tr("None")));
        help.push(f.tr("<em>Hardware address</em> always uses the MAC address of this interface."));
        help.push(f.tr("<em>None</em> sends no client identifier at all."));
    }
    fields.push(
        field("sendclientid", "Preferred client ID", Select(options))
            .default("auto")
            .help(help.join("<br>")),
    );
    fields.push(field(
        "clientid",
        "Client ID to send when requesting DHCP",
        Text,
    ));
}

fn ppp(f: &Form, net: &Interface, proto: Protocol, fields: &mut Vec<Field>) {
    let echo = text(net.row, "keepalive").unwrap_or_default();
    let (failure, interval) = echo
        .split_once([' ', ','])
        .filter(|(a, b)| {
            !a.is_empty() && !b.is_empty() && a.bytes().chain(b.bytes()).all(|n| n.is_ascii_digit())
        })
        .unwrap_or((echo, echo));
    if f.available.has("ipv6") {
        fields.push(
            field(
                "ppp_ipv6",
                "Obtain IPv6 address",
                Select(f.options(&[("auto", "Automatic"), ("0", "Disabled"), ("1", "Manual")])),
            )
            .default("auto")
            .help(f.tr("Enable IPv6 negotiation on the PPP link")),
        );
    }
    fields.extend([
        request_prefix(f,Text),no_release(f),
        field("_keepalive_failure","LCP echo failure threshold",Text).hint("5").default(failure).help(f.tr("Presume peer to be dead after given amount of LCP echo failures, use 0 to ignore failures")),
        field("_keepalive_interval","LCP echo interval",Text).hint("1").default(interval).help(f.tr("Send LCP echo requests at the given interval in seconds, only effective in conjunction with failure threshold")),
    ]);
    if proto == Protocol::Pppoe {
        fields.push(
            field("host_uniq", "Host-Uniq tag content", Text)
                .hint(f.page.lang.tr("auto"))
                .help(f.tr("Raw hex-encoded bytes. Leave empty unless your ISP require this")),
        );
    }
    let mtu = net
        .device()
        .and_then(|name| match f.live.links.device(&name).get("mtu") {
            Some(Json::Int(n)) if *n > 0 => Some(n.to_string()),
            _ => None,
        })
        .unwrap_or_else(|| "1500".into());
    fields.extend([
        field("demand","Inactivity timeout",Text).hint("0").help(f.tr("Close inactive connection after the given amount of seconds, use 0 to persist connection")),
        field("mtu","Override MTU",Text).hint(&mtu),
    ]);
}

fn multipath(f: &Form) -> Field {
    let values=[
        ("off","Off","Disables this interface for MPTCP"),
        ("on","On","No special configuration"),
        ("master","Master","Sets default route for all traffic"),
        ("backup","Backup","Hot standby; use this interface; do not forward traffic until no other interface is available (faster)"),
        ("handover","Handover","Cold standby; Establish a connection only when no other interface is available (slower)"),
    ].into_iter().map(|(key,title,help)|{
        let title=f.tr(title);
        (key.into(),format!(r#"<span class="hide-open">{title}</span><div class="hide-close" style="min-width:25vw"><strong>{title}</strong><br><span style="white-space:normal">{}</span></div>"#,f.tr(help)))
    }).collect();
    field("multipath","Multi-Path TCP",Rich(values)).default("off").help(format!(r#"{} <a href="https://www.rfc-editor.org/rfc/rfc8684.html" target="_blank">RFC8684</a><br>{}"#,f.tr("Multi-Path TCP"),f.tr("For packets originating from this device, e.g. VPN.")))
}

fn classes(f: &Form) -> Options {
    use std::collections::{BTreeMap, BTreeSet};
    let mut classes = BTreeMap::<&str, BTreeSet<&str>>::new();
    for (net, status) in f.live.links.states() {
        for prefix in status
            .get("ipv6-prefix")
            .and_then(Json::as_array)
            .unwrap_or_default()
        {
            if let Some(name) = text(prefix, "class") {
                classes.entry(name).or_default().insert(net);
            }
        }
    }
    let mut options = vec![("local".into(), format!("local ({})", f.tr("Local ULA")))];
    for (name, networks) in classes {
        if name == "local" {
            continue;
        }
        let group = networks.into_iter().collect::<Vec<_>>().join(", ");
        let label = if name == group {
            escape(name)
        } else {
            format!("{} ({})", escape(name), escape(&group))
        };
        options.push((name.into(), label));
    }
    options
}

fn advanced(f: &Form, net: &Interface, proto: Protocol) -> Vec<Field> {
    let mut fields=vec![field("force_link","Force link",Flag).default(if proto==Protocol::Static{"1"}else{"0"}).help(f.tr("Set interface properties regardless of the link carrier (If set, carrier sense events do not invoke hotplug handlers)."))];
    match proto {
        Protocol::Dhcp => {
            fields.push(
                field("broadcast", "Use broadcast flag", Flag)
                    .help(f.tr("Required for certain ISPs, e.g. Charter with DOCSIS 3")),
            );
            client_id(f, false, &mut fields);
            fields.push(field(
                "vendorid",
                "Vendor Class to send when requesting DHCP",
                Text,
            ));
        }
        Protocol::Dhcp6 => client_id(f, true, &mut fields),
        Protocol::Ppp | Protocol::Pppoe => ppp(f, net, proto, &mut fields),
        _ => {}
    }
    fields.push(
        field("defaultroute", "Use default gateway", Flag)
            .default("1")
            .help(f.tr("If unchecked, no default route is configured")),
    );
    if !matches!(proto, Protocol::None | Protocol::Static) {
        fields.push(
            field("peerdns", "Use DNS servers advertised by peer", Flag)
                .default("1")
                .help(f.tr("If unchecked, the advertised DNS server addresses are ignored")),
        );
    }
    fields.extend([
        field("dns","Use custom DNS servers",List),
        field("dns_metric","DNS weight",Text).hint("0").help(f.tr("The DNS server entries in the local resolv.conf are primarily sorted by the weight specified here")),
        field("metric","Use gateway metric",Text).hint("0").help(f.tr("Metric is an ordinal, where a gateway with 1 is chosen 1st, 2 is chosen 2nd, 3 is chosen 3rd, etc")),
    ]);
    if f.available.has("mptcp") {
        fields.push(multipath(f));
    }
    for (key, title) in [
        ("ip4table", "Override IPv4 routing table"),
        ("ip6table", "Override IPv6 routing table"),
    ] {
        let options = f
            .available
            .tables
            .iter()
            .map(|(label, index)| (label.clone(), format!("{} ({index})", escape(label))))
            .collect::<Options>();
        fields.push(field(
            key,
            title,
            if options.is_empty() {
                Text
            } else {
                Combo(options)
            },
        ));
    }
    if matches!(proto, Protocol::Dhcp6 | Protocol::Ppp | Protocol::Pppoe) {
        fields.push(field("sourcefilter","IPv6 source routing",Flag).default("1").help(f.tr("Automatically handle multiple uplink interfaces using source-based policy routing.")));
    }
    fields.extend([
        field("delegate","Delegate IPv6 prefixes",Flag).default("1").help(f.tr("Enable downstream delegation of IPv6 prefixes available on this interface")),
        field("ip6assign","IPv6 assignment length",Combo(f.options(&[("","disabled"),("64","64")]))).help(f.tr("Assign a part of given length of every public IPv6-prefix to this interface")),
        field("ip6hint","IPv6 assignment hint",Text).hint("0").help(f.tr("Assign prefix parts using this hexadecimal subprefix ID for this interface.")),
        field("ip6class","IPv6 prefix filter",Choices(classes(f))).help(f.tr("If set, downstream subnets are only allocated from the given IPv6 prefix classes.")),
        field("ip6ifaceid","IPv6 suffix",Text).hint("::1").help(f.tr("Optional. Allowed values: 'eui64', 'random', fixed value like '::1' or '::1:2'. When IPv6 prefix (like 'a:b:c:d::') is received from a delegating server, use the suffix (like '::1') to form the IPv6 address ('a:b:c:d::1') for the interface.")),
        field("ip6weight","IPv6 preference",Text).hint("0").help(f.tr("When delegating prefixes to multiple downstreams, interfaces with a higher preference value are considered first when allocating subnets.")),
    ]);
    fields
}

pub(super) fn modal(f: &Form, id: &str) -> Result<String, Status> {
    f.cfg.interface(id)?;
    let net = f
        .live
        .interfaces(&f.cfg.network)
        .into_iter()
        .find(|net| net.name == id && net.state.editable())
        .ok_or(Status::Bad)?;
    let proto = net.proto.ok_or(Status::Bad)?;
    let p = f.page;
    let d = f.disabled;
    let mut body = format!(
        r#"<div class="cbi-value" data-name="_ifacestat_modal" data-widget="CBI.DummyValue"><label class="cbi-value-title">{}</label><div class="cbi-value-field"><output for="cbid.network.{id}._ifacestat_modal"><div id="{id}-ifc-status" class="ifacebadge large">{}</div></output></div></div>"#,
        p.t("Status"),
        display::modal(p, f.live, &f.cfg.network, &net)
    );
    let choices = f
        .live
        .protocols()
        .map(|x| (x.name().into(), p.t(x.title())))
        .collect();
    f.render_field(
        &mut body,
        id,
        net.row,
        &field("proto", "Protocol", Select(choices)).default(proto.name()),
    );
    let _ = write!(
        body,
        r#"<div class="cbi-value hidden" data-name="_switch_proto" data-widget="CBI.ButtonValue"><label class="cbi-value-title">{}</label><div class="cbi-value-field"><output><button class="cbi-button cbi-button-apply" data-op="switch"{d}>{}</button></output></div></div>"#,
        p.t("Really switch protocol?"),
        p.t("Switch protocol")
    );
    for opt in general(f, &net, proto) {
        let row = if opt.key == "_net_device" && proto == Protocol::Ppp {
            &Json::Null
        } else {
            net.row
        };
        f.render_field(&mut body, id, row, &opt)
    }
    let mut adv = String::new();
    for opt in advanced(f, &net, proto) {
        f.render_field(&mut adv, id, net.row, &opt)
    }
    let mut tabs = vec![
        ("general", "General Settings", body),
        ("advanced", "Advanced Settings", adv),
    ];
    if f.available.has("firewall") {
        let mut zone = String::new();
        f.render_field(
            &mut zone,
            id,
            &Json::Null,
            &super::zone::choice(
                &f.renderer(),
                &f.live.links,
                &f.cfg.firewall,
                "_zone",
                Some(id),
            ),
        );
        tabs.push(("firewall", "Firewall Settings", zone));
    }
    if super::pools::available(f) {
        tabs.push(("dhcp", "DHCP Server", super::pools::render(f, &net, proto)));
    }
    let heading = format!("{} » {}", p.t("Interfaces"), escape(id));
    Ok(f.panel(id, &heading, "interface", &tabs))
}

pub(super) fn create_dialog(f: &Form) -> String {
    let sid = "_new_";
    let mut html = format!(
        r#"<div class="modal cbi-modal interface-modal" data-kind="new" data-edit="{sid}" role="dialog" aria-modal="true"><h4>{}</h4><div id="cbi-network" class="cbi-map"><div class="cbi-section"><div id="cbi-network-{sid}" class="cbi-section-node" data-section-id="{sid}">"#,
        f.tr("Add new interface...")
    );
    let choices = f
        .live
        .protocols()
        .map(|p| (p.name().into(), f.tr(p.title())))
        .collect();
    let fields = [
        field("name", "Name", Text).hint(f.page.lang.tr("New interface name…")),
        field("proto", "Protocol", Select(choices)),
        field("_net_device", "Device", Device(devices_for(f, sid, None))),
    ];
    for opt in fields {
        f.render_field(&mut html, sid, &Json::Null, &opt);
    }
    let _ = write!(
        html,
        r#"</div></div></div><div class="right"><button class="btn" data-op="dismiss">{}</button> <button class="cbi-button cbi-button-positive important" data-op="create"{}>{}</button></div></div>"#,
        f.tr("Cancel"),
        f.disabled,
        f.tr("Create interface")
    );
    html
}

pub(super) fn create<'a>(f: &Form<'a>, data: &Json) -> Result<super::Edit<'a>, Status> {
    use super::super::{check::interfaces::problem, instances::shape};
    use super::string;
    let id = text(data, "name").ok_or(Status::Bad)?;
    let proto = f
        .live
        .protocol(text(data, "proto").ok_or(Status::Bad)?)
        .ok_or(Status::Bad)?;
    if problem("name", id).is_some()
        || id == "loopback"
        || f.live.links.states().any(|(n, _)| n == id)
    {
        return Err(Status::Bad);
    }
    let mut edit = super::Edit::new();
    let mut fields = vec![("proto".into(), string(proto.name()))];
    if proto != Protocol::Ppp {
        shape(data, 3)?;
        let device = text(data, "_net_device").ok_or(Status::Bad)?;
        if problem("_net_device", device).is_some() || device.strip_prefix('@') == Some(id) {
            return Err(Status::Bad);
        }
        if !device.is_empty() {
            fields.push(("device".into(), string(device)));
        }
    } else {
        shape(data, 2)?;
    }
    edit.network
        .named_values(&f.cfg.network, "interface", id, Json::Object(fields))?;
    Ok(edit)
}

fn keepalive(failure: &str, interval: &str) -> Result<Option<Json>, Status> {
    let interval = if interval.is_empty() {
        1
    } else {
        interval.parse::<u32>().map_err(|_| Status::Bad)?
    };
    if interval == 0 {
        return Err(Status::Bad);
    }
    if failure.is_empty() && interval == 1 {
        return Ok(None);
    }
    let failure = if failure.is_empty() {
        5
    } else {
        failure.parse::<u32>().map_err(|_| Status::Bad)?
    };
    Ok(Some(super::string(format!("{failure} {interval}"))))
}

pub(super) fn plan<'a>(
    f: &Form<'a>,
    id: &str,
    data: &Json,
    create_pool: bool,
) -> Result<super::Edit<'a>, Status> {
    use super::super::{check::interfaces::active, instances::shape, patch::Target};
    use super::{form::name, string};
    let (id, row) = f.cfg.interface(id)?;
    let net = f
        .live
        .interfaces(&f.cfg.network)
        .into_iter()
        .find(|n| n.name == id && n.state.editable())
        .ok_or(Status::Bad)?;
    let proto = net.proto.ok_or(Status::Bad)?;
    let dest = f
        .live
        .protocol(text(data, "proto").ok_or(Status::Bad)?)
        .ok_or(Status::Bad)?;
    let mut edit = super::Edit::new();
    let mut target = Target::new("network", id);
    let mut expected = 1;
    target
        .delta
        .change("proto", row.get("proto"), Some(string(dest.name())));
    let list = matches!(data.get("ipaddr"), Some(Json::Array(_)));
    let old_list = matches!(row.get("ipaddr"), Some(Json::Array(_)))
        || text(row, "ipaddr").is_some_and(list_address);
    if dest == Protocol::Static && proto == dest {
        if old_list && !list {
            return Err(Status::Bad);
        }
        if let Some(gw) = text(data, "gateway").filter(|v| !v.is_empty())
            && values(data, "ipaddr")
                .iter()
                .any(|v| v.split('/').next() == Some(gw))
        {
            return Err(Status::Bad);
        }
    }
    for opt in general(f, &net, proto)
        .into_iter()
        .chain(advanced(f, &net, proto))
    {
        let key = opt.key;
        // Both floating PPP and physical link selectors write device;
        // only the selector belonging to the chosen protocol owns it.
        if key == "_net_device" && proto == Protocol::Ppp && dest == proto
            || key == "_modem_device" && dest != proto
        {
            continue;
        }
        if key == "netmask" && list {
            if !old_list {
                target.delta.change("netmask", row.get("netmask"), None);
            }
            continue;
        }
        let value = if active(proto.name(), key, |k| text(data, k)) {
            expected += 1;
            opt.parse(data)?
        } else {
            None
        };
        if matches!(key, "_keepalive_failure" | "_keepalive_interval") {
            continue;
        }
        if key == "_net_device"
            && value
                .as_ref()
                .and_then(Json::as_str)
                .and_then(|s| s.strip_prefix('@'))
                == Some(id)
        {
            return Err(Status::Bad);
        }
        let uci = name(key);
        target.delta.change(uci, row.get(uci), value);
    }
    if proto.ppp() {
        let echo = if proto == dest {
            keepalive(
                text(data, "_keepalive_failure").ok_or(Status::Bad)?,
                text(data, "_keepalive_interval").ok_or(Status::Bad)?,
            )?
        } else {
            None
        };
        target.delta.change("keepalive", row.get("keepalive"), echo);
    }
    if f.available.has("firewall") {
        expected += 1;
        super::zone::assign(
            &f.cfg.firewall,
            &mut edit.firewall,
            id,
            text(data, "_zone").ok_or(Status::Bad)?,
        )?;
    }
    if super::pools::available(f) {
        expected += 1;
        super::pools::plan(
            f,
            &net,
            proto,
            data.get("_dhcp").ok_or(Status::Bad)?,
            &mut edit,
        )?;
        if create_pool {
            if dest != proto {
                return Err(Status::Bad);
            }
            super::pools::create(f.cfg, &mut edit, &net, proto)?;
        }
    } else if create_pool {
        return Err(Status::Bad);
    }
    shape(data, expected)?;
    edit.network.updates.push(target);
    Ok(edit)
}

#[cfg(test)]
mod tests {
    use super::super::string;
    use super::*;
    #[test]
    fn ppp_echo_is_one_option_not_two_overwriting_writes() {
        for (failure, interval, want) in [
            ("", "", None),
            ("", "1", None),
            ("", "2", Some("5 2")),
            ("0", "", Some("0 1")),
            ("7", "20", Some("7 20")),
        ] {
            assert_eq!(keepalive(failure, interval).unwrap(), want.map(string));
        }
        assert!(keepalive("3", "0").is_err());
    }
}
