//! Pools are selected by the network reference, not by a coincident
//! section name. DHCPv6-PD, RA flags and NDP depend on role and mode.
//! Text catalogue: LuCI luci-mod-network, Apache-2.0.
use super::super::{
    check::interfaces::{pool_problem, pool_visible, subnet},
    instances::shape,
    patch::Target,
    values,
};
use super::{
    Edit, Json, Packages, Status, escape, flag,
    form::{Control::*, Field, Form, Options, field},
    state::{Interface, Protocol},
    string, text,
};
use std::fmt::Write as _;

fn rfc(n: u32, fragment: &str) -> String {
    format!(
        r#"<a href="https://www.rfc-editor.org/rfc/rfc{n}{fragment}" target="_blank">RFC{n}</a>"#
    )
}

fn timer(f: &Form, meaning: &str) -> String {
    format!(
        "{} {}",
        f.tr("Units: milliseconds. 0 means unspecified."),
        f.tr(meaning)
    )
}

fn nat64(f: &Form) -> String {
    format!(
        "{} {}",
        f.tr(r#"Announce NAT64 prefix in <abbr title="Router Advertisement">RA</abbr> messages."#),
        f.tr("See %s and %s.")
            .replacen("%s", &rfc(6146, ""), 1)
            .replacen("%s", &rfc(8781, ""), 1)
    )
}

fn dnr(f: &Form) -> String {
    [
        f.tr(r#"Specifies a fixed list of encrypted DNS server addresses to announce via DHCPv6/<abbr title="Router Advertisement">RA</abbr> (see %s)."#).replace("%s",&rfc(9463,"")),
        f.tr("IPv4 addresses are only supported if <code>odhcpd</code> also handles DHCPv4."),
        f.tr("Syntax: <code>&lt;numeric priority&gt; &lt;domain-name&gt; [IP,...] [SVC parameter ...]</code>"),
        f.tr("Example: <code>100 dns.example.com 2001:db8::53,192.168.1.53 alpn=doq port=853</code>"),
        f.tr("Note: the <code>_lifetime=&lt;seconds&gt;</code> SVC parameter sets the lifetime of the announced server (use <code>0</code> to indicate a server which should no longer be used)."),
    ].join("<br>").replace("&amp;lt;","&lt;").replace("&amp;gt;","&gt;")
}

fn rich(f: &Form, entries: &[(&str, &str, &str)]) -> Options {
    entries.iter().map(|(key,label,help)|{
        let title=f.tr(label);
        let body=if *key=="hybrid"&&entries.iter().all(|(id,_,_)|*id!="server"){
            f.tr(r#"Operate in <em>relay mode</em> if a designated master interface is configured and active, otherwise disable <abbr title="Neighbour Discovery Protocol">NDP</abbr> proxying."#)
        }else if *key=="hybrid"{f.tr("Operate in <em>relay mode</em> if a designated master interface is configured and active, otherwise fall back to <em>server mode</em>.")}else{f.tr(help)};
        ((*key).to_string(),format!(r#"<span class="hide-open">{title}</span><div class="hide-close" style="min-width:25vw"><strong>{title}</strong><br><span style="white-space:normal">{body}</span></div>"#))
    }).collect()
}

fn rows<'a>(cfg: &'a Packages, network: &str) -> impl Iterator<Item = (&'a str, &'a Json)> {
    cfg.dhcp.iter().filter(move |(_, row)| {
        text(row, ".type") == Some("dhcp") && text(row, "interface") == Some(network)
    })
}

fn other_master<'a>(cfg: &'a Packages, id: &str) -> Option<&'a str> {
    cfg.dhcp
        .iter()
        .find(|(_, row)| {
            text(row, ".type") == Some("dhcp")
                && text(row, "interface") != Some(id)
                && text(row, "master") == Some("1")
        })
        .map(|(name, row)| text(row, "interface").unwrap_or(name))
}

type Tab = (&'static str, &'static str, Vec<Field>);

fn layout(f: &Form, net: &Interface, proto: Protocol) -> Vec<Tab> {
    let v4 = subnet(
        &values(net.row, "ipaddr"),
        text(net.row, "netmask").unwrap_or_default(),
    );
    let mask = v4.mask.as_deref().unwrap_or_default();
    let mut tabs=vec![
    ("general","General Setup",vec![
field("ignore","Ignore interface",Flag).help(f.tr("Disable <abbr title=\"Dynamic Host Configuration Protocol\">DHCP</abbr> for this interface (dnsmasq only).")),
field("dynamicdhcp","Dynamic <abbr title=\"Dynamic Host Configuration Protocol\">DHCP</abbr>",Flag).default("1").help(f.tr("Dynamically allocate DHCP addresses for clients. If disabled, only clients having static leases will be served.")),
field("leasetime","Lease time",Text).default("12h").help(f.tr("Expiry time of leased addresses, minimum is 2 minutes (<code>2m</code>).")),
field("force","Force",Flag).help(f.tr("Force DHCP on this network even if another server is detected (dnsmasq only).")),
field("dhcp_option","DHCP-Options",List).help(f.tr("Define additional DHCP options,  for example \"<code>6,192.168.2.1,192.168.2.2</code>\" which advertises different DNS servers to clients (dnsmasq only).")),
field("dhcp_option_force","Force DHCP-Options",List).help(f.tr("As DHCP-Options; send unsolicited (dnsmasq only)."))]),
("ipv4","IPv4 Settings",vec![
field("dhcpv4","DHCPv4 Service",Rich(rich(f,&[("disabled","disabled","Do not provide DHCPv4 services on this interface."),("server","enabled","Provide DHCPv4 services on this interface.")]))).help(f.tr("Enable or disable DHCPv4 services on this interface.")),
field("start",f.page.lang.context("Start","DHCP IP range start address"),Text).default("100").help(f.tr("Lowest leased address as offset from the network address.")),
field("limit","Limit",Text).default("150").help(f.tr("Maximum number of leased addresses.")),
field("netmask","<abbr title=\"Internet Protocol Version 4\">IPv4</abbr>-Netmask",Text).hint(mask).help(f.tr("Override the netmask sent to clients. Normally it is calculated from the subnet that is served (dnsmasq only)."))]),
("ipv6","IPv6 Settings",vec![
field("master","Designated master",Flag).help(f.tr("Set this interface as master for RA and DHCPv6 relaying as well as NDP proxying.")),
field("ra","<abbr title=\"Router Advertisement\">RA</abbr>-Service",Rich(rich(f,&[("","disabled","Do not send any <abbr title=\"Router Advertisement, ICMPv6 Type 134\">RA</abbr> messages on this interface."),("server","server mode","Send <abbr title=\"Router Advertisement, ICMPv6 Type 134\">RA</abbr> messages advertising this device as IPv6 router."),("relay","relay mode","Forward <abbr title=\"Router Advertisement, ICMPv6 Type 134\">RA</abbr> messages received on the designated master interface to downstream interfaces."),("hybrid","hybrid mode","")]))).help(f.tr("Configures the operation mode of the <abbr title=\"Router Advertisement\">RA</abbr> service on this interface.")),
field("dhcpv6","DHCPv6-Service",Rich(rich(f,&[("","disabled","Do not offer DHCPv6 service on this interface."),("server","server mode","Provide a DHCPv6 server on this interface and reply to DHCPv6 solicitations and requests."),("relay","relay mode","Forward DHCPv6 messages between the designated master interface and downstream interfaces."),("hybrid","hybrid mode","")]))).help(f.tr("Configures the operation mode of the DHCPv6 service on this interface.")),
field("dns","Announce IPv4/6 DNS servers",List).help([f.tr("Specifies a fixed list of DNS server addresses to announce via DHCPv6."),f.tr("Specifies a fixed list of DNS server addresses to announce via RA."),f.tr("If left unspecified, the device will announce itself as DNS server unless the <em>Local IPv6 DNS server</em> option is disabled.")].join("<br>")),
field("dns_service","Local IPv6 DNS server",Flag).default("1").help(f.tr("Announce this device as IPv6 DNS server.")),
field("dnr","Announce encrypted DNS servers",List).help(dnr(f)),
field("domain","Announce DNS domains",List).help(f.tr("Specifies a fixed list of DNS search domains to announce via DHCPv6.")),
field("ndp","<abbr title=\"Neighbour Discovery Protocol\">NDP</abbr>-Proxy",Rich(rich(f,&[("","disabled","Do not proxy any <abbr title=\"Neighbour Discovery Protocol\">NDP</abbr> packets."),("relay","relay mode","Forward <abbr title=\"Neighbour Discovery Protocol\">NDP</abbr> <abbr title=\"Neighbour Solicitation, Type 135\">NS</abbr> and <abbr title=\"Neighbour Advertisement, Type 136\">NA</abbr> messages between the designated master interface and downstream interfaces."),("hybrid","hybrid mode","")]))).help(f.tr("Configures the operation mode of the NDP proxy service on this interface.")),
field("ndproxy_routing","Learn routes",Flag).default("1").help(f.tr("Set up routes for proxied IPv6 neighbours.")),
field("ndproxy_slave","NDP-Proxy slave",Flag).help(f.tr("Set interface as NDP-Proxy external slave. Default is off."))]),
("dhcpv6","DHCPv6 Settings",vec![
field("dhcpv6_pd","DHCPv6-<abbr title=\"Prefix Delegation\">PD</abbr>",Flag).help(f.tr("Toggle IPv6 PD via DHCPv6.")),
field("dhcpv6_pd_min_len","<abbr title=\"Prefix Delegation\">PD</abbr> minimum length",Text).hint("62").help(f.tr("Configures the minimum delegated prefix length assigned to a requesting downstream router, potentially overriding a requested prefix length. If left unspecified, the device will assign the smallest available prefix greater than or equal to the requested prefix.")),
field("ntp","NTP Servers",List).help(escape(f.page.lang.context("DHCPv6 option 56. %s.","DHCPv6 option 56. RFC5908 link")).replace("%s",&rfc(5908,"#section-4")))]),
("ipv6-ra","IPv6 RA Settings",vec![
field("ra_default","Default router",Rich(rich(f,&[("","automatic","Announce this device as default router if a local IPv6 default route is present."),("1","on available prefix","Announce this device as default router if a public IPv6 prefix is available, regardless of local default route availability."),("2","forced","Announce this device as default router regardless of whether a prefix or default route is present.")]))).help(f.tr("Configures the default router advertisement in <abbr title=\"Router Advertisement\">RA</abbr> messages.")),
field("ra_slaac","Enable <abbr title=\"Stateless Address Auto Config\">SLAAC</abbr>",Flag).default("1").help(f.tr("Set the autonomous address-configuration flag in the prefix information options of sent <abbr title=\"Router Advertisement\">RA</abbr> messages. When enabled, clients will perform stateless IPv6 address autoconfiguration.")),
field("ra_preference","Router Priority",Select(f.options(&[("low","Low"),("medium","Medium"),("high","High")]))).default("medium").help(f.tr("A tie-breaker for clients and their routes when multiple routers exist on the same network.")),
field("ra_flags","<abbr title=\"Router Advertisement\">RA</abbr> Flags",Multi(rich(f,&[("managed-config","managed config (M)","The <em>Managed address configuration</em> (M) flag indicates that IPv6 addresses are available via DHCPv6."),("other-config","other config (O)","The <em>Other configuration</em> (O) flag indicates that other information, such as DNS servers, is available via DHCPv6."),("home-agent","mobile home agent (H)","The <em>Mobile IPv6 Home Agent</em> (H) flag indicates that the device is also acting as Mobile IPv6 home agent on this link.")]))).help(f.tr("Specifies the flags sent in <abbr title=\"Router Advertisement\">RA</abbr> messages, for example to instruct clients to request further information via stateful DHCPv6.")),
field("_ra_pio_flags","RA <abbr title=\"Prefix Information Option\">PIO</abbr> Flags",Multi(rich(f,&[("pd","prefix delegation (PD) preferred (P)","The PD <em>preferred</em> (P) flag indicates that the network prefers clients use PD instead of individual addresses via DHCPv6 or SLAAC. Requires DHCPv6 and DHCPv6-PD.")]))).help(f.tr("Allow <abbr title=\"Prefix Information Option\">PIO</abbr> flags sent in RA messages, globally for all prefixes.")),
field("ra_pref64","NAT64 prefix",Text).hint("64:ff9b::/96").help(nat64(f)),
field("ra_maxinterval","Max <abbr title=\"Router Advertisement\">RA</abbr> interval",Text).hint("600").help(f.tr("Maximum time allowed  between sending unsolicited <abbr title=\"Router Advertisement, ICMPv6 Type 134\">RA</abbr>. Default is 600 seconds.")),
field("ra_mininterval","Min <abbr title=\"Router Advertisement\">RA</abbr> interval",Text).hint("200").help(f.tr("Minimum time allowed  between sending unsolicited <abbr title=\"Router Advertisement, ICMPv6 Type 134\">RA</abbr>. Default is 200 seconds.")),
field("ra_reachabletime","<abbr title=\"Router Advertisement\">RA</abbr> Reachability Timer",Text).hint("0").help(timer(f,"Dictates how long a node assumes a neighbor is reachable after a reachability confirmation; published in <abbr title=\"Router Advertisement\">RA</abbr> messages.")),
field("ra_retranstime","<abbr title=\"Router Advertisement\">RA</abbr> Retransmission Timer",Text).hint("0").help(timer(f,"Controls retransmitted Neighbor Solicitation messages; published in <abbr title=\"Router Advertisement\">RA</abbr> messages.")),
field("ra_lifetime","<abbr title=\"Router Advertisement\">RA</abbr> Lifetime",Text).hint("2700").help(f.tr("Router Lifetime published  in <abbr title=\"Router Advertisement, ICMPv6 Type 134\">RA</abbr> messages.  Maximum is 9000 seconds.")),
field("ra_mtu","<abbr title=\"Router Advertisement\">RA</abbr> MTU",Text).hint("0").help(f.tr("The <abbr title=\"Maximum Transmission Unit\">MTU</abbr>  to be published in <abbr title=\"Router Advertisement, ICMPv6 Type 134\">RA</abbr> messages. Minimum is 1280 bytes.")),
field("ra_hoplimit","<abbr title=\"Router Advertisement\">RA</abbr> Hop Limit",Text).hint("0").help(f.tr("The maximum hops  to be published in <abbr title=\"Router Advertisement\">RA</abbr> messages. Maximum is 255 hops.")),
field("max_preferred_lifetime","IPv6 Preferred Prefix Lifetime",Combo(f.options(&[("5m","5m (5 minutes)"),("45m","45m (45 minutes - default)"),("3h","3h (3 hours)"),("12h","12h (12 hours)"),("7d","7d (7 days)")]))).hint("45m").help(f.tr("Maximum preferred lifetime for a prefix.")),
field("max_valid_lifetime","IPv6 Valid Prefix Lifetime",Combo(f.options(&[("5m","5m (5 minutes)"),("90m","90m (90 minutes - default)"),("3h","3h (3 hours)"),("12h","12h (12 hours)"),("7d","7d (7 days)")]))).hint("90m").help(f.tr("Maximum valid lifetime for a prefix."))])
    ];
    let dnsmasq = f.available.has("dnsmasq");
    let odhcpd = f.available.has("odhcpd");
    let dhcpv4 = f
        .available
        .features
        .get("odhcpd")
        .is_some_and(|d| flag(d, "dhcpv4"));
    if dhcpv4 {
        tabs[1].2.insert(1,field("ipv6_only_preferred","IPv6-Only Preferred",Text).default("0").help(
            f.tr("Specifies how often (in seconds) clients should check whether IPv6-only mode is still preferred (see %s, odhcpd only).").replace("%s",&rfc(8925,""))));
    }
    for (name, _, fields) in &mut tabs {
        fields.retain(|field| match *name {
            "general" if field.key == "ignore" => dnsmasq,
            "general" if matches!(field.key, "force" | "dhcp_option" | "dhcp_option_force") => {
                proto == Protocol::Static && dnsmasq
            }
            "general" => proto == Protocol::Static,
            "ipv4" => {
                proto == Protocol::Static
                    && match field.key {
                        "dhcpv4" => dhcpv4 || dnsmasq,
                        "netmask" => dnsmasq,
                        _ => true,
                    }
            }
            _ => odhcpd,
        });
        if let Some(master) = fields.iter_mut().find(|f| f.key == "master")
            && let Some(other) = other_master(f.cfg, net.name)
        {
            master.help = f
                .tr(r#"Interface "%h" is already marked as designated master."#)
                .replace("%h", &escape(other));
        }
    }
    tabs.retain(|(_, _, fields)| !fields.is_empty());
    tabs
}

pub(super) fn available(f: &Form) -> bool {
    f.available.has("dnsmasq") || f.available.has("odhcpd")
}

pub(super) fn render(f: &Form, net: &Interface, proto: Protocol) -> String {
    let id = escape(net.name);
    let locked = other_master(f.cfg, net.name).is_some();
    let mut out = format!(
        r#"<div class="cbi-value" id="cbi-network-{id}-_dhcp" data-name="_dhcp" data-widget="CBI.ContainerValue"><div id="cbi-dhcp-dhcp" class="cbi-section">"#
    );
    let mut matches = rows(f.cfg, net.name).peekable();
    if matches.peek().is_none() {
        let label = f.tr("Set up DHCP Server");
        let _ = write!(
            out,
            r#"<div class="cbi-section-create"><p>{} &nbsp; </p><button class="cbi-button cbi-button-add" title="{label}" data-op="create-pool"{}>{label}</button></div>"#,
            f.tr("No DHCP Server configured for this interface"),
            f.disabled
        );
    } else {
        let tabs = layout(f, net, proto);
        for (sid, row) in matches {
            out.push_str(r#"<ul class="cbi-tabmenu">"#);
            for (i, (key, title, _)) in tabs.iter().enumerate() {
                let active = if i == 0 {
                    "cbi-tab"
                } else {
                    "cbi-tab-disabled"
                };
                let _ = write!(
                    out,
                    r##"<li class="{active}" data-tab="{key}"><a href="#" aria-current="{}">{}</a></li>"##,
                    i == 0,
                    f.tr(title)
                );
            }
            let master=f.tr("Operate in <em>relay mode</em> if an upstream IPv6 prefix is present, otherwise disable service.");
            let lock = if locked { " data-master-locked" } else { "" };
            let _ = write!(
                out,
                r#"</ul><div id="cbi-dhcp-{sid}" class="cbi-section-node cbi-section-node-tabbed" data-initialized="true" data-section-id="{sid}" data-pool="{sid}" data-upstream="{}"{lock}>"#,
                escape(&master)
            );
            for (i, (key, title, fields)) in tabs.iter().enumerate() {
                let active = if i == 0 {
                    r#" data-tab-active="true""#
                } else {
                    ""
                };
                let _ = write!(
                    out,
                    r#"<div id="container.dhcp.{sid}.{key}" data-tab="{key}" data-tab-title="{}"{active}>"#,
                    f.tr(title)
                );
                for opt in fields {
                    f.render_option(&mut out, "dhcp", sid, row, opt);
                }
                out.push_str("</div>");
            }
            out.push_str("</div>");
        }
    }
    out.push_str("</div></div>");
    out
}

pub(super) fn create<'a>(
    cfg: &'a Packages,
    edit: &mut Edit<'a>,
    net: &Interface,
    proto: Protocol,
) -> Result<(), Status> {
    if rows(cfg, net.name).next().is_some() {
        return Err(Status::Bad);
    }
    let mut opts = vec![("interface".into(), string(net.name))];
    if proto == Protocol::Static {
        for (key, value) in [
            ("start", "100"),
            ("limit", "150"),
            ("leasetime", "12h"),
            ("dhcpv4", "server"),
        ] {
            opts.push((key.into(), string(value)));
        }
    } else {
        opts.push(("ignore".into(), string("1")));
    }
    edit.dhcp
        .named_values(&cfg.dhcp, "dhcp", net.name, Json::Object(opts))
}

pub(super) fn plan<'a>(
    f: &Form<'a>,
    net: &Interface,
    proto: Protocol,
    data: &Json,
    edit: &mut Edit<'a>,
) -> Result<(), Status> {
    let count = rows(f.cfg, net.name).count();
    shape(data, count)?;
    if count == 0 {
        return Ok(());
    }
    let tabs = layout(f, net, proto);
    let mut has_master = other_master(f.cfg, net.name).is_some();
    for (id, row) in rows(f.cfg, net.name) {
        let form = data.get(id).ok_or(Status::Bad)?;
        let master = text(form, "master") == Some("1");
        let role_allows = matches!(proto, Protocol::None | Protocol::Static);
        if master && has_master && text(row, "master") != Some("1") {
            return Err(Status::Bad);
        }
        has_master |= master;
        if (master || !role_allows)
            && ["ra", "dhcpv6"]
                .iter()
                .any(|key| text(form, key) == Some("server"))
        {
            return Err(Status::Bad);
        }
        let mut expected = 0;
        let mut target = Target::new("dhcp", id);
        let empty = values(form, "dns").is_empty();
        for field in tabs.iter().flat_map(|(_, _, fields)| fields) {
            let key = field.key;
            let active = pool_visible(key, |k| text(form, k), empty);
            let value = if active {
                expected += 1;
                field.parse_with(form, pool_problem)?
            } else {
                None
            };
            let (uci, value) = match key {
                "_ra_pio_flags" => ("dhcpv6_pd_preferred", value.map(|_| string("1"))),
                "ra_flags" if active && value.is_none() => {
                    ("ra_flags", Some(Json::Array(vec![string("none")])))
                }
                _ => (key, value),
            };
            target.delta.change(uci, row.get(uci), value);
        }
        shape(form, expected)?;
        edit.dhcp.updates.push(target);
    }
    Ok(())
}
