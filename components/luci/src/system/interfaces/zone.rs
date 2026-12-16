//! Membership changes are scoped to the old zone and the destination.
//! A custom zone inherits each default policy separately; no service is
//! restarted and no packet filter is installed by this editor.
use super::super::{
    check::interfaces::identifier,
    control::{Control, Field, Renderer, field},
    patch::Target,
    rows::{Journal, Rows},
    values,
};
use super::{Json, Status, escape, string, text};
use crate::overview::{Network, natural, zone_style};
use std::fmt::Write as _;

fn zones(cfg: &Rows) -> impl Iterator<Item = (&str, &Json)> {
    cfg.iter().filter(|(_, r)| text(r, ".type") == Some("zone"))
}

fn current<'a>(cfg: &'a Rows, network: &str) -> Option<(&'a str, &'a Json)> {
    zones(cfg).find(|(_, r)| values(r, "network").contains(&network))
}

pub(in crate::system) fn choice(
    f: &Renderer,
    links: &Network,
    cfg: &Rows,
    key: &'static str,
    network: Option<&str>,
) -> Field {
    let mut options = vec![(
        String::new(),
        format!(
            r#"<span class="zonebadge" style="{}"><em>{}</em></span>"#,
            zone_style(""),
            f.tr("unspecified")
        ),
    )];
    let mut available = zones(cfg)
        .filter_map(|(_, row)| Some((text(row, "name")?, row)))
        .collect::<Vec<_>>();
    available.sort_by(|a, b| natural(a.0, b.0));
    for (zone, row) in available {
        let mut label = format!(
            r#"<span class="zonebadge" style="{}"><strong>{}</strong>"#,
            zone_style(zone),
            escape(zone)
        );
        let names = values(row, "network");
        if names.is_empty() {
            let _ = write!(label, "<em>{}</em>", f.tr("(empty)"));
        }
        for name in names {
            let _ = write!(label, r#"<span class="ifacebadge">{}: "#, escape(name));
            let mut empty = true;
            for (_, dev) in links
                .interfaces()
                .filter(|(n, d)| *n == name && !d.is_empty())
            {
                let (icon, title) = links.badge(f.page, dev, true);
                let _ = write!(
                    label,
                    r#"<img title="{title}" src="/luci-static/resources/icons/{icon}.svg">"#
                );
                empty = false;
            }
            if empty {
                let _ = write!(label, "<em>{}</em>", f.tr("(empty)"));
            }
            label.push_str("</span>");
        }
        label.push_str("</span>");
        options.push((zone.into(), label));
    }
    let old = network
        .and_then(|id| current(cfg, id))
        .and_then(|(_, r)| text(r, "name"))
        .unwrap_or_default();
    field(key,"Create / Assign firewall-zone",Control::Combo(options)).default(old)
        .help(f.tr("Choose the firewall zone you want to assign to this interface. Select <em>unspecified</em> to remove the interface from the associated zone or fill out the <em>custom</em> field to define a new zone and attach the interface to it."))
}

fn membership<'a>(edit: &mut Journal<'a>, id: &'a str, row: &Json, network: &str, add: bool) {
    let mut members = values(row, "network");
    if add {
        if members.contains(&network) {
            return;
        }
        members.push(network);
    } else {
        members.retain(|s| *s != network);
    }
    let list =
        (!members.is_empty()).then(|| Json::Array(members.into_iter().map(string).collect()));
    let mut target = Target::new("firewall", id);
    target.delta.change("network", row.get("network"), list);
    edit.updates.push(target);
}

pub(in crate::system) fn assign<'a>(
    cfg: &'a Rows,
    edit: &mut Journal<'a>,
    network: &str,
    destination: &str,
) -> Result<(), Status> {
    if !destination.is_empty() && !identifier(destination) {
        return Err(Status::Bad);
    }
    if let Some((id, row)) = current(cfg, network) {
        if text(row, "name") == Some(destination) {
            return Ok(());
        }
        membership(edit, id, row, network, false);
    }
    if destination.is_empty() {
        return Ok(());
    }
    if let Some((id, row)) = zones(cfg).find(|(_, r)| text(r, "name") == Some(destination)) {
        membership(edit, id, row, network, true);
    } else {
        let defaults = cfg
            .iter()
            .find(|(_, r)| text(r, ".type") == Some("defaults"))
            .map(|(_, r)| r);
        let mut fields = vec![("name".into(), string(destination))];
        for key in ["input", "output", "forward"] {
            let policy = defaults
                .and_then(|r| text(r, key))
                .unwrap_or("DROP")
                .to_ascii_uppercase();
            let policy = match policy.as_str() {
                v @ ("ACCEPT" | "REJECT") => v,
                _ => "DROP",
            };
            fields.push((key.into(), string(policy)));
        }
        fields.push(("network".into(), Json::Array(vec![string(network)])));
        edit.append("zone", Json::Object(fields));
    }
    Ok(())
}
