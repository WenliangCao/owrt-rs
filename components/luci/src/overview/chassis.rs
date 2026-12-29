//! AX3000T rear view follows the DSA labels, never the order of an RPC array.
use super::{Json, Page, escape, field, ports::PortSummary};
use std::fmt::Write as _;

pub(super) fn supported(board: &Json) -> bool {
    match field(board, "board_name") {
        "xiaomi,mi-router-ax3000t" | "xiaomi,mi-router-ax3000t-ubootmod" => true,
        "" => matches!(
            field(board, "model"),
            "Xiaomi Mi Router AX3000T" | "Xiaomi Router AX3000T"
        ),
        _ => false,
    }
}

fn cuboid(out: &mut String, class: &str, front: &str, rear: &str, top: &str) {
    let _ = write!(
        out,
        r#"<div class="ax-box {class}"><i class="ax-front">{front}</i><i class="ax-back">{rear}</i><i class="ax-left"></i><i class="ax-right"></i><i class="ax-top">{top}</i><i class="ax-base"></i></div>"#
    );
}

pub(super) fn render(page: &Page<'_>, ports: &[PortSummary]) -> String {
    let hint = page.label(
        "Drag or use arrow keys to rotate. Home resets the view.",
        "拖动或使用方向键旋转，Home 键复位",
    );
    let mut sockets = String::new();
    let mut labels = String::new();
    for name in ["wan", "lan2", "lan3", "lan4"] {
        let link = ports
            .iter()
            .find(|p| p.name == name)
            .and_then(|p| p.carrier);
        let (state, label) = match link {
            Some(true) => ("up", page.label("Connected", "已连接")),
            Some(false) => ("down", page.label("No link", "无链路")),
            None => ("unknown", page.label("Unknown", "未知")),
        };
        let _ = write!(
            sockets,
            r#"<span class="{state}" title="{name} · {label}"></span>"#
        );
        let _ = write!(labels, " · {name} {label}");
    }
    let mut out = format!(
        r##"<div class="ax-stage" data-ax role="group" aria-label="AX3000T{}" aria-description="{hint}"><svg class="ax-static" aria-hidden="true" viewBox="0 0 240 220" width="200" height="184"><g fill="#eef1f5" stroke="#bcc6d1"><rect x="12" y="5" width="21" height="166" rx="2"/><rect x="77" y="5" width="21" height="166" rx="2"/><rect x="142" y="5" width="21" height="166" rx="2"/><rect x="207" y="5" width="21" height="166" rx="2"/><path d="M8 169h224l-8 40H16Z"/><path d="M8 169h224l6 26v9H2v-9Z" fill="#fafafa"/><path d="M2 195h236M112 200h16"/></g></svg><div class="ax-scene" aria-hidden="true" hidden>"##,
        escape(&labels)
    );
    let rear = format!(
        r#"<b class="ax-reset"></b><b class="ax-dc"></b><b class="ax-jacks">{sockets}</b><b class="ax-mesh"></b>"#
    );
    cuboid(&mut out, "ax-spine", "", &rear, "");
    cuboid(&mut out, "ax-tray", "", "", "");
    cuboid(
        &mut out,
        "ax-lid",
        r#"<b class="ax-light"></b>"#,
        "",
        r#"<b class="ax-vents"></b>"#,
    );
    for side in ["a", "b", "c", "d"] {
        let _ = write!(out, r#"<div class="ax-arm ax-{side}">"#);
        cuboid(&mut out, "ax-hinge", "", "", "");
        cuboid(&mut out, "ax-blade", "", "", "");
        out.push_str("</div>");
    }
    let _ = write!(
        out,
        r#"</div><div class="ax-controls" hidden><button type="button" data-pose="0" title="{hint}">{}</button><button type="button" data-pose="180">{}</button><button type="button" data-pose="90">{}</button><button type="button" data-pose="top">{}</button></div></div>"#,
        page.label("Front", "正面"),
        page.label("Rear", "背面"),
        page.label("Side", "侧面"),
        page.label("Top", "俯视")
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{config::Theme, i18n::Catalog};
    #[test]
    fn board_identity_and_missing_links_are_not_guessed() {
        let board = |id: &str| {
            Json::Object(vec![
                ("board_name".into(), Json::Str(id.into())),
                ("model".into(), Json::Str("Xiaomi Mi Router AX3000T".into())),
            ])
        };
        assert!(supported(&board("xiaomi,mi-router-ax3000t")));
        assert!(!supported(&board("other,ax3000t-clone")));
        assert!(!supported(&Json::Null));
        let page = Page {
            requested_path: "admin/status/overview",
            lang: &Catalog::read("en".into()),
            theme: Theme::Auto,
            host: "test",
            recovery: false,
        };
        let port = |name: &str, carrier| PortSummary {
            name: name.into(),
            carrier,
            speed: None,
            zones: vec![],
            networks: vec![],
        };
        let html = render(
            &page,
            &[
                port("lan4", Some(false)),
                port("wan", Some(true)),
                port("lan2", None),
            ],
        );
        assert!(html.contains("wan Connected · lan2 Unknown · lan3 Unknown · lan4 No link"));
        assert_eq!(html.matches("ax-box ax-blade").count(), 4);
    }
}
