//! Only options actually offered by this build can be submitted. A
//! missing globals section is valid and must not be silently created.
use super::super::{
    check::interfaces::global_problem,
    patch::Target,
    render::{description, dropdown_end, item},
    rows::Journal,
};
use super::{Json, Page, Rows, Status, escape, string, text};
use std::fmt::Write as _;

#[derive(Clone, Copy)]
enum Control {
    Value,
    Flag,
    Steering,
    Flows,
}
impl Control {
    fn widget(self) -> &'static str {
        match self {
            Self::Flag => "FlagValue",
            Self::Steering => "ListValue",
            _ => "Value",
        }
    }
}

fn fields(multipath: bool) -> impl Iterator<Item = (&'static str, &'static str, Control)> {
    [
        ("ula_prefix", "IPv6 ULA-Prefix", Control::Value),
        ("dhcp_default_duid", "Default DUID", Control::Value),
        ("multipath", "Multi-Path TCP", Control::Flag),
        (
            "tcp_l3mdev",
            "TCP Layer 3 Master Device (tcp_l3mdev) accept",
            Control::Flag,
        ),
        (
            "udp_l3mdev",
            "UDP Layer 3 Master Device (udp_l3mdev) accept",
            Control::Flag,
        ),
        ("packet_steering", "Packet Steering", Control::Steering),
        (
            "steering_flows",
            r#"Steering flows (<abbr title="Receive Packet Steering">RPS</abbr>)"#,
            Control::Flows,
        ),
    ]
    .into_iter()
    .filter(move |(key, _, _)| multipath || *key != "multipath")
}

fn help(page: &Page, key: &str) -> String {
    let tr = |s: &str| description(page.lang.tr(s));
    match key{
        "ula_prefix"=>format!("{} {} {}",
           tr("Unique Local Address (%s) - prefix <code>fd00::/8</code> (the L bit is always 1).")
              .replace("%s",r#"<a href="https://datatracker.ietf.org/doc/html/rfc4193#section-3" target="_blank">RFC4193</a>"#),
           tr("ULA for IPv6 is analogous to IPv4 private network addressing."),
           tr("This prefix is randomly generated at first install.")),
        "dhcp_default_duid"=>format!("{}<br>{}",tr(r#"The default <abbr title="DHCP Unique Identifier">DUID</abbr> for this device, used when acting as a DHCP server or client. The client identifier can be overridden on a per-interface basis."#),
            tr("This identifier is randomly generated the first time the device is booted.")),
        "multipath"=>tr("For packets originating from this device, e.g. VPN."),
        "tcp_l3mdev"|"udp_l3mdev"=>format!("{}<br>{}",
           tr("%s services running on this device in the default VRF context (ie., not bound to any VRF device) shall work across all VRF domains.").replace("%s",if key=="tcp_l3mdev"{"TCP"}else{"UDP"}),
           tr("Off means VRF traffic will be handled exclusively by sockets bound to VRFs.")),
        "packet_steering"=>tr("Enable packet steering across CPUs. May help or hinder network speed."),
        _=>format!("{} {}",tr("Directs packet flows to specific CPUs where the local socket owner listens (the local service)."),
            tr("Note: this setting is for local services on the device only (not for forwarding).")),
    }
}

fn sections(rows: &Rows) -> impl Iterator<Item = (&str, &Json)> {
    rows.iter()
        .filter(|(_, v)| text(v, ".type") == Some("globals"))
}

pub(super) fn render(out: &mut String, page: &Page, rows: &Rows, multipath: bool, disabled: &str) {
    if sections(rows).next().is_none() {
        let _ = write!(
            out,
            "<em>{}</em>",
            page.t("This section contains no values yet")
        );
    }
    for (sid, row) in sections(rows) {
        let _ = write!(
            out,
            r#"<div id="cbi-network-{sid}" class="cbi-section-node" data-section-id="{sid}" data-global>"#
        );
        let mode = text(row, "packet_steering").unwrap_or("1");
        for (key, title, control) in fields(multipath) {
            let id = format!("cbid.network.{sid}.{key}");
            let val = text(row, key).unwrap_or_default();
            let hide = if matches!(control, Control::Flows) && !matches!(mode, "1" | "2") {
                " hidden"
            } else {
                ""
            };
            let label = description(page.lang.tr(title));
            let _ = write!(
                out,
                r#"<div class="cbi-value{hide}" id="cbi-network-{sid}-{key}" data-field="{id}" data-name="{key}" data-widget="CBI.{}"><label class="cbi-value-title" for="widget.{id}">{label}</label><div class="cbi-value-field">"#,
                control.widget()
            );
            match control {
                Control::Value => {
                    let _ = write!(
                        out,
                        r#"<div id="{id}"><input id="widget.{id}" type="text" class="cbi-input-text" value="{}"{disabled}></div>"#,
                        escape(val)
                    );
                }
                Control::Flag => {
                    let checked = if val == "1" { " checked" } else { "" };
                    let _ = write!(
                        out,
                        r#"<div id="{id}" class="cbi-checkbox"><input id="widget.{id}" type="checkbox" value="1"{disabled}{checked}><label for="widget.{id}"></label></div>"#
                    );
                }
                Control::Steering => {
                    let _ = write!(
                        out,
                        r#"<div id="{id}"><select id="widget.{id}" class="cbi-input-select"{disabled}>"#
                    );
                    for (v, label) in [
                        ("", "-- Please choose --"),
                        ("0", "Disabled"),
                        ("1", "Enabled"),
                        ("2", "Enabled (all CPUs)"),
                    ] {
                        let chosen = if v == mode { " selected" } else { "" };
                        let _ = write!(
                            out,
                            r#"<option value="{v}"{chosen}>{}</option>"#,
                            page.t(label)
                        );
                    }
                    out.push_str("</select></div>");
                }
                Control::Flows => {
                    let _ = write!(
                        out,
                        r#"<div id="{id}" class="cbi-dropdown" optional tabindex="0"{disabled}><ul tabindex="-1">"#
                    );
                    for (v, label) in [
                        ("", "Standard: none"),
                        ("128", "Suggested: 128"),
                        ("256", "256"),
                    ] {
                        item(out, v, val, &page.t(label));
                    }
                    if !matches!(val, "" | "128" | "256") {
                        item(out, val, val, &escape(val))
                    }
                    let _ = write!(
                        out,
                        r#"<li data-value="-" unselectable><input type="text" class="create-item-input" placeholder="{}" inputmode="text" enterkeyhint="done"{disabled}></li>"#,
                        page.t("-- custom --")
                    );
                    dropdown_end(out, val);
                }
            }
            let _ = write!(
                out,
                r#"<div class="cbi-value-description">{}</div></div></div>"#,
                help(page, key)
            );
        }
        out.push_str("</div>");
    }
}

pub(super) fn apply<'a>(
    rows: &'a Rows,
    data: &Json,
    multipath: bool,
    journal: &mut Journal<'a>,
) -> Result<(), Status> {
    let Json::Object(entries) = data else {
        return Err(Status::Bad);
    };
    if entries.len() != sections(rows).count() {
        return Err(Status::Bad);
    }
    for (sid, row) in sections(rows) {
        let form = data.get(sid).ok_or(Status::Bad)?;
        let Json::Object(options) = form else {
            return Err(Status::Bad);
        };
        let flows = matches!(text(form, "packet_steering"), Some("1" | "2"));
        if options.len() != fields(multipath).count() - usize::from(!flows) {
            return Err(Status::Bad);
        }
        let mut target = Target::new("network", sid);
        for (key, _, control) in fields(multipath) {
            let value = if matches!(control, Control::Flows) && !flows {
                None
            } else {
                let raw = text(form, key).ok_or(Status::Bad)?;
                if global_problem(key, raw).is_some() {
                    return Err(Status::Bad);
                }
                if raw.is_empty() || matches!(control, Control::Flag) && raw == "0" {
                    None
                } else {
                    Some(string(raw))
                }
            };
            target.delta.change(key, row.get(key), value);
        }
        journal.updates.push(target);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use owrt_ubus::json::parse;

    #[test]
    fn hidden_flows_removed_and_missing_or_extra_options_rejected() {
        let rows=Rows::new(parse(r#"{"g":{".index":0,".type":"globals",".name":"g","packet_steering":"2","steering_flows":"32","opaque":"keep"}}"#).unwrap()).unwrap();
        let submit = |data: &str, mptcp| {
            let mut j = Journal::new("network", vec![]);
            apply(&rows, &parse(data).unwrap(), mptcp, &mut j)?;
            Ok::<_, Status>(j)
        };
        let valid = r#"{"g":{"ula_prefix":"fd45::/48","dhcp_default_duid":"01fe34","tcp_l3mdev":"0","udp_l3mdev":"1","packet_steering":"0"}}"#;
        let j = submit(valid, false).unwrap();
        assert_eq!(j.updates[0].delta.remove, [string("steering_flows")]);
        assert!(submit(valid, true).is_err());
        for bad in [
            valid.replace("/48", "/129"),
            valid.replace("fe34", "fe345"),
            valid.replace("tcp_l3mdev", "opaque"),
            valid.replace(r#""packet_steering":"0""#, r#""packet_steering":"1""#),
        ] {
            assert!(submit(&bad, false).is_err());
        }
    }

    #[test]
    fn checkbox_captions_share_unique_native_targets() {
        use crate::{config::Theme, i18n::Catalog};
        let page = Page {
            requested_path: "admin/network/network",
            lang: &Catalog::read(String::new()),
            theme: Theme::Auto,
            host: "router",
            recovery: false,
        };
        let mut html = String::new();
        let rows = Rows::new(
            parse(r#"{"g":{".type":"globals",".name":"g",".index":0,"tcp_l3mdev":"1"}}"#).unwrap(),
        )
        .unwrap();
        render(&mut html, &page, &rows, false, " disabled");
        for (key, checked) in [("tcp_l3mdev", true), ("udp_l3mdev", false)] {
            let id = format!("widget.cbid.network.g.{key}");
            let attr = format!(r#"id="{id}""#);
            assert_eq!(html.matches(&attr).count(), 1);
            assert_eq!(html.matches(&format!(r#"for="{id}""#)).count(), 2);
            let input = html
                .split('<')
                .find(|tag| tag.starts_with("input ") && tag.contains(&attr))
                .unwrap();
            assert!(input.contains(r#"type="checkbox""#) && input.contains(" disabled"));
            assert_eq!(input.contains(" checked"), checked);
        }
        assert!(!html.contains("data-widget-id"));
    }
}
