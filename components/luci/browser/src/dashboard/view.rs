use super::{Dashboard, number, text};
use crate::{html::escape, icons::icon, value::Value};
use std::collections::BTreeSet;
use std::fmt::Write as _;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Element, HtmlElement, HtmlInputElement};

const UNKNOWN: &str = "—";
const INTERFACES: &str = "/cgi-bin/luci/admin/network/network";

fn show(value: Option<f64>, render: impl FnOnce(f64) -> String) -> String {
    value.map_or_else(|| UNKNOWN.to_owned(), render)
}

fn bytes(mut value: f64, speed: bool) -> String {
    let units = ["B", "KB", "MB", "GB", "TB", "PB", "EB"];
    let mut unit = 0;
    while value >= 1000. && unit < units.len() - 1 {
        value /= 1000.;
        unit += 1;
    }
    let suffix = if speed { "/s" } else { "" };
    let decimals = if unit == 0 || value >= 100. {
        0
    } else if value >= 10. {
        1
    } else {
        2
    };
    format!("{value:.decimals$} {}{suffix}", units[unit])
}

fn counter(data: &Value, key: &str) -> Option<f64> {
    text(data, key)
        .parse::<u64>()
        .ok()
        .map(|value| value as f64)
}

fn duration(value: Option<f64>) -> String {
    value.map_or_else(
        || UNKNOWN.into(),
        |value| {
            let value = value as u64;
            let days = value / 86400;
            let hours = value / 3600 % 24;
            let minutes = value / 60 % 60;
            if days > 0 {
                format!("{days}d {hours}h")
            } else if hours > 0 {
                format!("{hours}h {minutes}m")
            } else {
                format!("{minutes}m")
            }
        },
    )
}

fn set(card: &Element, key: &str, value: &str) -> Result<(), JsValue> {
    let node = card
        .query_selector(&format!("[data-{key}]"))?
        .ok_or(JsValue::NULL)?;
    node.set_text_content(Some(value));
    Ok(())
}

fn chart(card: &Element, html: &str) -> Result<(), JsValue> {
    card.query_selector("[data-chart]")?
        .ok_or(JsValue::NULL)?
        .set_inner_html(html);
    Ok(())
}

fn dots(
    samples: impl Iterator<Item = Option<f64>>,
    max: Option<f64>,
    tone: &'static str,
) -> String {
    let samples = samples.collect::<Vec<_>>();
    let scale = max.unwrap_or_else(|| samples.iter().flatten().copied().fold(0., f64::max));
    let count = super::SAMPLES - samples.len();
    let mut out = format!(r#"<div class="lx-dots {tone}">"#);
    for (index, point) in std::iter::repeat_n(None, count).chain(samples).enumerate() {
        let height = point
            .filter(|value| *value > 0. && scale > 0.)
            .map_or(0, |value| {
                ((value / scale).clamp(0., 1.) * 5.).ceil() as usize
            });
        let mark = if index + 1 == super::SAMPLES {
            " current"
        } else {
            ""
        };
        let _ = write!(out, r#"<span class="{mark}">"#);
        for level in (0..5).rev() {
            out.push_str(if level < height {
                r#"<i class="lit"></i>"#
            } else {
                "<i></i>"
            });
        }
        out.push_str("</span>");
    }
    out.push_str("</div>");
    out
}

fn meter(parts: &[(f64, &str)]) -> String {
    let mut bar = String::from(r#"<div class="lx-meter">"#);
    for (value, tone) in parts {
        let _ = write!(
            bar,
            r#"<i class="{tone}" style="width:{:.2}%"></i>"#,
            value.clamp(0., 100.)
        );
    }
    bar.push_str("</div>");
    bar
}

fn property(title: &str, value: &str) -> String {
    if value.is_empty() {
        return String::new();
    }
    format!("<div><dt>{title}</dt><dd>{}</dd></div>", escape(value))
}

fn ip(link: &Value) -> String {
    let v4 = text(link, "ip4");
    if v4.is_empty() { text(link, "ip6") } else { v4 }
}

fn title(row: &Value, primary: &str, fallback: &str) -> String {
    let name = text(row, primary);
    if name.is_empty() {
        text(row, fallback)
    } else {
        name
    }
}

fn badge(count: usize, title: &str) -> String {
    format!(r#"<span class="lx-pill good">{count} {title}</span>"#)
}

impl Dashboard {
    fn replace_controls(&self, id: &str, key: &str, html: &str) -> Result<(), JsValue> {
        let parent = self.element(id)?;
        let focused = self
            .doc
            .active_element()
            .filter(|active| parent.contains(Some(active)))
            .and_then(|active| active.get_attribute(key));
        parent.set_inner_html(html);
        if let Some(focused) = focused {
            let buttons = parent.query_selector_all(&format!("[{key}]"))?;
            for index in 0..buttons.length() {
                if let Some(button) = buttons
                    .item(index)
                    .and_then(|node| node.dyn_into::<HtmlElement>().ok())
                    && button.get_attribute(key).as_deref() == Some(&focused)
                {
                    return button.focus();
                }
            }
        }
        Ok(())
    }

    pub(super) fn heroes(&self) -> Result<(), JsValue> {
        let state = self.state.borrow();
        let live = &state.live;
        let traffic = live.get("traffic");
        let flow = self.element("lx-flow")?;
        let device = text(&traffic, "device");
        set(
            &flow,
            "badge",
            if device.is_empty() { "WAN" } else { &device },
        )?;
        let rate = state.rates.back().copied().flatten();
        set(
            &flow,
            "value",
            &show(rate.map(|(rx, tx)| rx + tx), |total| bytes(total, true)),
        )?;
        set(
            &flow,
            "rx",
            &format!(
                "↓ {}",
                show(rate.map(|(rx, _)| rx), |reading| bytes(reading, true))
            ),
        )?;
        set(
            &flow,
            "tx",
            &format!(
                "↑ {}",
                show(rate.map(|(_, tx)| tx), |reading| bytes(reading, true))
            ),
        )?;
        flow.query_selector("[data-directions]")?
            .ok_or(JsValue::NULL)?
            .remove_attribute("hidden")?;
        let read = |key| show(counter(&traffic, key), |total| bytes(total, false));
        set(
            &flow,
            "meta",
            &format!(
                "{} ↓ {} · ↑ {}",
                self.label("Total", "累计"),
                read("rx"),
                read("tx")
            ),
        )?;
        chart(
            &flow,
            &dots(
                state
                    .rates
                    .iter()
                    .map(|point| point.map(|(rx, tx)| rx + tx)),
                None,
                "warm",
            ),
        )?;

        let cpu = self.element("lx-cpu")?;
        let cores = number(&live.get("cpu"), "cores")
            .filter(|count| *count > 0.)
            .map(|value| format!("{value:.0}C"));
        let temp = number(live, "temp").map(|value| format!("{:.1}°C", value / 1000.));
        let badge = temp
            .into_iter()
            .chain(cores)
            .collect::<Vec<_>>()
            .join(" · ");
        set(&cpu, "badge", &badge)?;
        set(
            &cpu,
            "value",
            &show(state.cpu.back().copied().flatten(), |load| {
                format!("{load:.0}%")
            }),
        )?;
        let load = live
            .get("load")
            .items()
            .filter_map(|value| value.0.as_f64())
            .take(3)
            .map(|load| format!("{:.2}", load / 65536.))
            .collect::<Vec<_>>()
            .join(" · ");
        set(
            &cpu,
            "meta",
            &format!(
                "{} {}",
                self.label("Load", "负载"),
                if load.is_empty() { UNKNOWN } else { &load }
            ),
        )?;
        chart(&cpu, &dots(state.cpu.iter().copied(), Some(100.), "cool"))?;

        let ram = self.element("lx-ram")?;
        let memory = live.get("memory");
        let total = number(&memory, "total").filter(|size| *size > 0.);
        let available = number(&memory, "available");
        let used = total
            .zip(available)
            .filter(|(total, available)| total >= available)
            .map(|(total, available)| total - available);
        let part = |value: Option<f64>| value.zip(total).map(|(value, total)| 100. * value / total);
        let to_size = |value| bytes(value, false);
        set(
            &ram,
            "value",
            &format!("{} / {}", show(used, to_size), show(total, to_size)),
        )?;
        set(
            &ram,
            "badge",
            &show(part(used), |rate| format!("{rate:.1}%")),
        )?;
        let cache = number(&memory, "cached");
        set(
            &ram,
            "meta",
            &format!(
                "{} {} · {} {}",
                self.label("Available", "可用"),
                show(available, to_size),
                self.label("Cached", "缓存"),
                show(cache, to_size)
            ),
        )?;
        let used = part(used).unwrap_or(0.);
        let buffered = part(number(&memory, "buffered"))
            .unwrap_or(0.)
            .clamp(0., 100. - used);
        let cached = part(cache).unwrap_or(0.).clamp(0., 100. - used - buffered);
        let mut plot = meter(&[(used, "used"), (buffered, "warm"), (cached, "good")]);
        if total.zip(available).is_some() {
            let _ = write!(
                plot,
                r#"<div class="lx-legend"><span>{}</span><span>{}</span><span>{}</span></div>"#,
                self.label("Used", "已用"),
                self.label("Buffers", "缓冲"),
                self.label("Cache", "缓存")
            );
        }
        chart(&ram, &plot)?;

        let clients = self.element("lx-online")?;
        let count = state
            .links
            .get("clients")
            .items()
            .filter(|row| row.get("online").0.as_bool() == Some(true))
            .count();
        let count = if state.links.get("visible_clients").truthy() {
            format!("{count}")
        } else {
            UNKNOWN.to_owned()
        };
        set(&clients, "value", &count)?;
        set(
            &clients,
            "meta",
            &format!(
                "{} {}",
                self.label("Uptime", "已运行"),
                duration(number(live, "uptime"))
            ),
        )?;
        let connections = number(live, "conn");
        let limit = number(live, "conn_max").filter(|max| *max > 0.);
        let percent = connections
            .zip(limit)
            .map(|(count, max)| 100. * count / max);
        let total = |value| format!("{value:.0}");
        chart(
            &clients,
            &format!(
                r#"<div class="lx-track"><span>{}</span><span>{} / {}</span></div>{}"#,
                self.label("Conntrack", "连接跟踪"),
                show(connections, total),
                show(limit, total),
                meter(&[(percent.unwrap_or(0.), "good")])
            ),
        )
    }

    pub(super) fn network(&self) -> Result<(), JsValue> {
        let state = self.state.borrow();
        let links = &state.links;
        let mut html = String::new();
        if let Some(head) = links.get("uplinks").items().next() {
            let protocol = text(&head, "proto");
            let caption = match protocol.as_str() {
                "pppoe" => "PPPoE",
                "dhcp" => "DHCP",
                "dhcpv6" => "DHCPv6",
                "static" => self.label("Static", "静态地址"),
                _ => &protocol,
            };
            let name = escape(&text(&head, "device"));
            let _ = write!(
                html,
                r#"<div class="lx-net-main"><b>{}</b><span>{}</span><strong>{}</strong><code>{name}</code></div>"#,
                escape(caption),
                duration(number(&head, "uptime")),
                escape(&ip(&head))
            );
        } else {
            let _ = write!(
                html,
                r#"<p class="lx-empty">{}</p>"#,
                self.label("No default route available", "暂无可用默认路由")
            );
        }
        let mut dns = BTreeSet::new();
        let mut gateway = String::new();
        let mut v6 = String::new();
        let mut prefix = String::new();
        for link in links.get("uplinks").items() {
            if gateway.is_empty() {
                gateway = text(&link, "gateway");
            }
            if v6.is_empty() {
                v6 = text(&link, "ip6");
            }
            if prefix.is_empty() {
                prefix = text(&link, "prefix");
            }
            dns.extend(
                link.get("dns")
                    .items()
                    .filter_map(|item| item.0.as_string()),
            );
        }
        html.push_str(r#"<dl class="lx-kv">"#);
        for (label, value) in [
            (self.label("Default gateway", "默认网关"), gateway),
            (self.label("LAN", "局域网"), text(links, "lan")),
            (
                self.label("DNS servers", "DNS 服务器"),
                dns.into_iter().collect::<Vec<_>>().join(" · "),
            ),
            ("IPv6", v6),
            (self.label("Delegated prefix", "委托前缀"), prefix),
        ] {
            html.push_str(&property(label, &value));
        }
        html.push_str("</dl>");
        self.element("lx-network")?.set_inner_html(&html);
        Ok(())
    }

    pub(super) fn topology(&self) -> Result<(), JsValue> {
        let state = self.state.borrow();
        let links = &state.links;
        let uplinks: Vec<_> = links.get("uplinks").items().collect();
        let clients: Vec<_> = links
            .get("clients")
            .items()
            .filter(|row| row.get("online").truthy())
            .collect();
        let host = self.root.get_attribute("data-host").unwrap_or_default();
        let lan = text(links, "lan");
        let mut html = format!(
            r#"<div class="lx-map{}{}"><div class="lx-uplinks">"#,
            if uplinks.is_empty() { " no-uplink" } else { "" },
            if clients.is_empty() { " no-peer" } else { "" }
        );
        let mut selected = None;
        for link in uplinks.iter().take(3) {
            let id = text(link, "name");
            let key = format!("uplink:{id}");
            let name = id.to_uppercase();
            let address = ip(link);
            let active = state.selected_node == key;
            node(&mut html, &key, &name, &address, active);
            if active {
                selected = Some((name, address, self.label("Uplink", "上行接口")));
            }
        }
        html.push_str(r#"</div>"#);
        let mut peers = String::from(r#"<div class="lx-peers">"#);
        for client in clients.iter().take(4) {
            let name = title(client, "name", "mac");
            let addr = text(client, "ip");
            let key = format!("client:{}", text(client, "mac"));
            let active = state.selected_node == key;
            node(&mut peers, &key, &name, &addr, active);
            if active {
                selected = Some((name, addr, self.label("Client", "终端")));
            }
        }
        html.push_str(r#"<div class="lx-router">"#);
        node(&mut html, "router", &host, &lan, selected.is_none());
        html.push_str(r#"</div>"#);
        html.push_str(&peers);
        if clients.len() > 4 {
            let _ = write!(
                html,
                r##"<a class="lx-map-more" href="#lx-client-search">+{} {}</a>"##,
                clients.len() - 4,
                self.label("clients", "台终端")
            );
        }
        html.push_str("</div></div>");
        let (name, address, kind) =
            selected.unwrap_or((host, lan, self.label("Local router", "本机")));
        let _ = write!(
            html,
            r#"<div class="lx-map-caption"><b>{}</b><code>{}</code><span>{kind}</span></div>"#,
            escape(&name),
            escape(&address)
        );
        self.element("lx-map-count")?
            .set_text_content(Some(&format!(
                "{} {} · {} {}",
                uplinks.len(),
                self.label("uplinks", "条链路"),
                clients.len(),
                self.label("online", "在线")
            )));
        self.replace_controls("lx-map", "data-node", &html)
    }

    pub(super) fn ports(&self) -> Result<(), JsValue> {
        let mut state = self.state.borrow_mut();
        let ports: Vec<_> = state.links.get("ports").items().collect();
        let live = state.live.get("ports");
        let exists = |port: &Value| text(port, "name") == state.selected_port;
        let selected = ports
            .iter()
            .find(|port| exists(port))
            .or_else(|| {
                ports
                    .iter()
                    .find(|port| live.get(&text(port, "name")).get("carrier").truthy())
            })
            .or_else(|| ports.first());
        let Some(port) = selected else {
            let empty = format!(
                r#"<p class="lx-empty">{}</p>"#,
                self.label("Physical ports unavailable", "未获取到物理网口")
            );
            if state.ports_html != empty {
                self.element("lx-ports")?.set_inner_html(&empty);
                state.ports_html = empty;
            }
            return Ok(());
        };
        let selected = text(port, "name");
        let current = live.get(&selected);
        let status = |port: &Value| match port.get("carrier").0.as_bool() {
            Some(true) => self.label("Up", "在线"),
            Some(false) => self.label("Down", "断开"),
            _ => UNKNOWN,
        };
        let rate = |port: &Value| {
            show(number(port, "speed"), |value| {
                if value >= 1000. {
                    format!("{} Gb/s", value / 1000.)
                } else {
                    format!("{value:.0} Mb/s")
                }
            })
        };
        let mut bar = String::from(r#"<div class="lx-port-body"><div class="lx-jacks">"#);
        for port in &ports {
            let name = text(port, "name");
            let current = live.get(&name);
            let class = if current.get("carrier").truthy() {
                "up"
            } else {
                ""
            };
            let active = name == selected;
            let name = escape(&name);
            let _ = write!(
                bar,
                r#"<button type="button" data-port="{name}" class="{class}" aria-pressed="{active}">{}<b>{name}</b><small>{}</small></button>"#,
                icon("ports"),
                rate(&current)
            );
        }
        let system = self.label("Network interfaces", "所属接口");
        let duplex = match text(&current, "duplex").as_str() {
            "full" => self.label("Full duplex", "全双工"),
            "half" => self.label("Half duplex", "半双工"),
            _ => "",
        };
        let name = port
            .get("networks")
            .items()
            .filter_map(|item| item.0.as_string())
            .collect::<Vec<_>>()
            .join(" / ");
        let link = if state.links.get("interfaces").truthy() {
            format!(
                r#"<a href="{INTERFACES}">{}</a>"#,
                self.label("Manage  ›", "管理  ›")
            )
        } else {
            String::new()
        };
        let _ = write!(
            bar,
            r#"</div><dl class="lx-port-facts">{}{}{}{}</dl></div>{link}"#,
            property(
                self.label("Negotiated link", "协商速率"),
                &format!("{} · {} {duplex}", rate(&current), status(&current))
            ),
            property(system, if name.is_empty() { UNKNOWN } else { &name }),
            property(
                self.label("Received", "累计接收"),
                &show(counter(&current, "rx"), |value| bytes(value, false))
            ),
            property(
                self.label("Sent", "累计发送"),
                &show(counter(&current, "tx"), |value| bytes(value, false))
            )
        );
        if state.ports_html != bar {
            self.replace_controls("lx-ports", "data-port", &bar)?;
            state.ports_html = bar;
        }
        Ok(())
    }

    pub(super) fn clients(&self) -> Result<(), JsValue> {
        let state = self.state.borrow();
        let links = &state.links;
        let clients = links.get("clients");
        let online = clients
            .items()
            .filter(|row| row.get("online").truthy())
            .count();
        let mut out = String::new();
        if links.get("visible_clients").truthy() {
            out.push_str(&badge(online, self.label("online", "在线")));
        }
        if clients.items().next().is_none() {
            let label = if links.get("visible_clients").truthy() {
                self.label("No clients detected", "暂无终端记录")
            } else {
                self.label("Client information unavailable", "无法读取终端信息")
            };
            let _ = write!(out, r#"<p class="lx-empty">{label}</p>"#);
        } else {
            out.push_str(r#"<div class="lx-table"><table><thead><tr>"#);
            for label in [
                self.label("Device", "设备"),
                self.label("IP address", "IP 地址"),
                self.label("MAC address", "MAC 地址"),
                self.label("Source", "来源"),
            ] {
                let _ = write!(out, r#"<th scope="col">{label}</th>"#);
            }
            out.push_str("</tr></thead><tbody>");
            for row in clients.items() {
                let name = title(&row, "name", "mac");
                let ip = text(&row, "ip");
                let address = text(&row, "mac");
                let (source, tone) = match text(&row, "source").as_str() {
                    "wifi" => ("Wi-Fi", "good"),
                    "neighbor" => ("LAN", "good"),
                    _ => (self.label("DHCP lease", "DHCP 租约"), "cool"),
                };
                let _ = write!(
                    out,
                    r#"<tr data-client><td>{}<b>{}</b></td><td><code>{}</code></td><td><code>{}</code></td><td><span class="lx-pill {tone}">{source}</span></td></tr>"#,
                    icon("device"),
                    escape(&name),
                    escape(if ip.is_empty() { UNKNOWN } else { &ip }),
                    escape(&address)
                );
            }
            out.push_str("</tbody></table></div>");
            let _ = write!(
                out,
                r#"<p class="lx-empty" data-no-match hidden>{}</p>"#,
                self.label("No matching clients", "没有匹配的终端")
            );
        }
        self.element("lx-clients")?.set_inner_html(&out);
        drop(state);
        self.filter()
    }

    pub(super) fn filter(&self) -> Result<(), JsValue> {
        let field = self
            .element("lx-client-search")?
            .dyn_into::<HtmlInputElement>()?;
        let query = field.value().to_lowercase();
        let root = self.element("lx-clients")?;
        let rows = root.query_selector_all("[data-client]")?;
        let mut count = 0;
        for index in 0..rows.length() {
            if let Some(row) = rows
                .item(index)
                .and_then(|node| node.dyn_into::<Element>().ok())
            {
                let label = row.text_content().unwrap_or_default().to_lowercase();
                let matches = query.split_whitespace().all(|term| label.contains(term));
                row.toggle_attribute_with_force("hidden", !matches)?;
                count += usize::from(matches);
            }
        }
        if let Some(empty) = root.query_selector("[data-no-match]")? {
            empty.toggle_attribute_with_force("hidden", count != 0)?;
        }
        Ok(())
    }
}

fn node(out: &mut String, key: &str, name: &str, caption: &str, active: bool) {
    let _ = write!(
        out,
        r#"<button type="button" data-node="{}" aria-pressed="{active}"><b>{}</b><small>{}</small></button>"#,
        escape(key),
        escape(name),
        escape(caption)
    );
}
