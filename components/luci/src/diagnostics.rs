//! Stock network diagnostics. A user may supply one host, not a program,
//! an option or a network range. cgi-io keeps its own execution ACL.
use crate::{
    bus::{Call, string},
    cgi::{Request, Response, Status},
    direct,
    html::escape,
    page::Page,
    session::Session,
};
use owrt_ubus::json::Json;
use std::fmt::Write as _;

pub const PATH: &str = "admin/network/diagnostics";

fn target(raw: &str) -> bool {
    if let Some((ip, zone)) = raw.split_once('%') {
        return ip.parse::<std::net::Ipv6Addr>().is_ok()
            && (1..=15).contains(&zone.len())
            && zone
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
    }
    if raw.contains(':') {
        return raw.parse::<std::net::Ipv6Addr>().is_ok();
    }
    let name = raw.strip_suffix('.').unwrap_or(raw);
    name.len() <= 253
        && name.split('.').all(|label| {
            (1..=63).contains(&label.len())
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
        })
}

pub(crate) struct Diagnostic(String);

impl Diagnostic {
    fn new(tool: &str, address: &str) -> Result<Self, Status> {
        let prefix = match tool {
            "ping" => "ping -4 -c 5 -W 1",
            "ping6" => "ping6 -6 -c 5",
            // L.env.rpctimeout is absent in both shipped headers.
            "traceroute" => "traceroute -4 -q 1 -w 1 -n -m 20",
            "traceroute6" => "traceroute6 -q 1 -w 2 -n",
            "nslookup" => "nslookup",
            _ => return Err(Status::Bad),
        };
        if !target(address) {
            return Err(Status::Bad);
        }
        let address = address.replace('%', "%25").replace(':', "%3A");
        Ok(Self(format!("{prefix} {address}").replace(' ', "%20")))
    }

    pub(crate) fn encoded(&self) -> &str {
        &self.0
    }
}

pub fn submit(req: &Request, s: &Session) -> Result<Response, Status> {
    req.action(&s.token, 2)?;
    let tool = req.posted("tool").ok_or(Status::Bad)?;
    let address = req.posted("address").ok_or(Status::Bad)?;
    direct::diagnostic(s, Diagnostic::new(tool, address)?)
}

pub fn view(p: &Page, bus: &mut impl Call, s: &Session) -> Result<String, Status> {
    let settings = s
        .invoke(bus, "uci", "get", [("config", string("luci"))])
        .map_err(Status::Ubus)?;
    let defaults = settings.get("values").and_then(|v| v.get("diag"));
    let mut out = format!(
        r#"<div id="view" data-diagnostics data-token="{}" data-dismiss="{}"><div class="cbi-map"><h2>{}</h2><div class="cbi-map-descr">{}</div><table class="table" role="presentation"><tr class="tr">"#,
        escape(&s.token),p.t("Dismiss"),p.t("Diagnostics"),
        p.t("Execution of various network commands to check the connection and name resolution to other systems.")
    );
    for (key, tool, label, ipv6) in [
        ("ping", "ping", "Ping", Some("/bin/ping6")),
        (
            "route",
            "traceroute",
            "Traceroute",
            Some("/bin/traceroute6"),
        ),
        ("dns", "nslookup", "Nslookup", None),
    ] {
        let value = defaults
            .and_then(|v| v.get(key))
            .and_then(Json::as_str)
            .filter(|v| !v.is_empty())
            .unwrap_or("openwrt.org");
        let name = p.t(label);
        let target = p.label("Target", "目标");
        let _ = write!(
            out,
            r#"<td class="td left view-card"><label><strong>{name}</strong><input type="text" aria-label="{name} {target}" autocapitalize="none" spellcheck="false" value="{}"></label><span class="diag-action">"#,
            escape(value)
        );
        // In the original, stat returns a Promise, so the second
        // operand of stat('/bin/...') || stat('/usr/bin/...') never runs.
        if ipv6.is_some_and(|path| {
            s.invoke(bus, "file", "stat", [("path", string(path))])
                .is_ok()
        }) {
            let _ = write!(
                out,
                r#"<div class="cbi-dropdown btn cbi-button cbi-button-action" tabindex="0"><ul tabindex="-1"><li data-value="{tool}" selected display="0">{} {name}</li><li data-value="{tool}6">{} {name}</li></ul><span class="more" tabindex="-1">···</span><span class="open" tabindex="-1">▾</span><div><input type="hidden" value="{tool}"></div></div>"#,
                p.t("IPv4"),
                p.t("IPv6")
            );
        } else {
            let _ = write!(
                out,
                r#"<button class="cbi-button cbi-button-action" data-tool="{tool}">{name}</button>"#
            );
        }
        out.push_str("</span></td>");
    }
    let output = p.label("Output", "诊断输出");
    let _ = write!(
        out,
        r#"</tr></table><div class="cbi-section"><div id="command-output"><label for="widget.command-output">{output}</label><textarea id="widget.command-output" readonly wrap="off" rows="20"></textarea></div></div></div></div>"#
    );
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_are_single_and_never_switches() {
        for host in [
            "192.0.2.1",
            "acme.invalid",
            "_tcp.service.invalid.",
            "2001:db8::1",
            "fe80::123%br-lan.2",
            "localhost",
        ] {
            assert!(target(host), "{host}");
        }
        for host in [
            "",
            ".",
            "host..",
            "::%",
            "fe80::1%a%b",
            "host%20name",
            "::1%a b",
            " -",
            "-q",
            "a\tq",
            "a\nb",
            "192.0.2.0/24",
            "name&stderr=0",
            "not:ip",
        ] {
            assert!(!target(host), "{host}");
        }
        assert!(!target(&"a".repeat(64)));
        assert!(!target(&format!("::1%{}", "z".repeat(16))));
    }

    #[test]
    fn only_selected_tools_can_reach_the_exec_form() {
        let Ok(cmd) = Diagnostic::new("ping6", "fe80::1%br-lan") else {
            panic!()
        };
        assert_eq!(cmd.encoded(), "ping6%20-6%20-c%205%20fe80%3A%3A1%25br-lan");
        assert!(Diagnostic::new("ping -q", "example.invalid").is_err());
        assert!(Diagnostic::new("ping", "-n").is_err());
    }
}
