//! One check on entry to Status / Overview, never on a poll or while
//! asking for consent. The fixed release feed is not the ASU build API.
use super::{
    Document, Element, JsCast, JsValue, Object, Result, Value, changes, child, get, listen, model,
    spawn_local, transport,
};
use web_sys::HtmlTemplateElement;

const RELEASES: &str = "https://downloads.openwrt.org";

#[derive(Debug, Clone, Copy, PartialOrd, Ord, PartialEq, Eq)]
struct Release([u32; 3], u32);

impl Release {
    fn parse(version: &str) -> Option<Self> {
        let (stable, rc) = match version.split_once("-rc") {
            Some((base, n)) => (base, n.parse().ok()?),
            None => (version, 99),
        };
        let mut parts = stable.split('.');
        let code = [
            parts.next()?.parse().ok()?,
            parts.next()?.parse().ok()?,
            parts.next()?.parse().ok()?,
        ];
        parts.next().is_none().then_some(Self(code, rc))
    }
}

// Unlike the build page's lexical chooser, the overview compares the
// numbers and offers the first newer channel, not the largest release.
fn choose(local: &str, options: [Option<String>; 3]) -> Option<(&'static str, String)> {
    let current = Release::parse(local)?;
    ["old stable", "stable", "release candidate"]
        .into_iter()
        .zip(options)
        .find_map(|(channel, value)| {
            let version = value?;
            (Release::parse(&version)? > current).then_some((channel, version))
        })
}

fn supports(info: &Value, board: &str) -> bool {
    let profiles = info.get("profiles");
    let Some(object) = profiles.0.dyn_ref::<Object>().filter(|_| profiles.is_map()) else {
        return false;
    };
    let keys = Object::keys(object);
    if keys.length() == 1 && keys.get(0).as_string().as_deref() == Some("generic") {
        return true;
    }
    !board.is_empty()
        && keys.iter().filter_map(|v| v.as_string()).any(|name| {
            name == board
                || profiles
                    .get(&name)
                    .get("supported_devices")
                    .items()
                    .any(|v| v.0.as_string().as_deref() == Some(board))
        })
}

fn put(msg: &Element, selector: &str, v: Value) -> Result {
    child(msg, selector)?.set_text_content(Some(v.0.as_string().as_deref().unwrap_or("?")));
    Ok(())
}

async fn check(doc: Document, cfg: Element, msg: Element) -> Result {
    let versions = transport::api(&format!("{RELEASES}/.versions.json"), None)
        .await?
        .success()?;
    let channels = ["oldstable_version", "stable_version", "upcoming_version"]
        .map(|key| versions.get(key).0.as_string());
    let Some((channel, version)) = choose(&get(&cfg, "data-current")?, channels) else {
        return Ok(());
    };
    let target = get(&cfg, "data-target")?;
    if !model::path(&target) || target.split('/').count() != 2 || !model::segment(&version) {
        return Ok(());
    }
    let url = format!("{RELEASES}/releases/{version}/targets/{target}/profiles.json");
    let info = transport::api(&url, None).await?.success()?;
    if !supports(&info, &get(&cfg, "data-board")?) {
        return Ok(());
    }
    let line = child(&msg, "[data-release]")?;
    let label = line
        .text_content()
        .ok_or(JsValue::NULL)?
        .replace("%s", channel);
    line.set_text_content(Some(&label));
    put(&msg, "[data-version]", info.get("version_number"))?;
    put(&msg, "[data-revision]", info.get("version_code"))?;
    put(
        &msg,
        "[data-kernel]",
        info.get("linux_kernel").get("version"),
    )?;
    child(&msg, "[data-notes]")?.set_attribute(
        "href",
        &format!(
            "https://openwrt.org/releases/{}/notes-{version}",
            model::branch(&version)
        ),
    )?;
    let dismiss = child(&msg, "[data-dismiss]")?;
    let notice = msg.clone();
    listen(&dismiss, "click", move |_| {
        let _ = notice.class_list().add_1("fade-out");
        let popup = notice.clone();
        let _ = changes::later(350, move || popup.remove());
    })?;
    let root = doc.get_element_by_id("maincontent").ok_or(JsValue::NULL)?;
    root.insert_before(&msg, root.first_child().as_ref())?;
    changes::later(60_000, move || msg.remove())
}

pub(super) fn activate(doc: &Document, cfg: Element) -> Result {
    let node = cfg
        .dyn_ref::<HtmlTemplateElement>()
        .ok_or(JsValue::NULL)?
        .content()
        .first_element_child()
        .ok_or(JsValue::NULL)?;
    if cfg.has_attribute("data-current") {
        let page = doc.clone();
        spawn_local(async move {
            // A missing or offline feed cannot prevent local status polling.
            let _ = check(page, cfg, node).await;
        });
        return Ok(());
    }
    let overlay = changes::overlay(doc)?;
    let prompt = overlay.clone();
    let skip = child(&node, "[data-skip]")?;
    listen(&skip, "click", move |_| {
        let _ = changes::close(&prompt);
    })?;
    overlay.append_child(&node)?;
    changes::present(&overlay, ".upgrade-question")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn priority_and_patch_sort_are_specific_to_status() {
        let choices = || ["24.10.11", "25.12.10", "26.04.0-rc1"].map(|s| Some(s.to_owned()));
        for (local, expected) in [
            ("24.10.9", Some("old stable")),
            ("25.12.7", Some("stable")),
            ("25.12.10", Some("release candidate")),
            ("26.04.0-rc1", None),
            ("26.04.0", None),
            ("25.12-SNAPSHOT", None),
            ("SNAPSHOT", None),
        ] {
            assert_eq!(choose(local, choices()).map(|v| v.0), expected);
        }
    }
    #[test]
    fn rc_order_and_invalid_channel_data() {
        let release = Release::parse("25.12.0").unwrap();
        for i in 1..99 {
            let rc = Release::parse(&format!("25.12.0-rc{i}")).unwrap();
            assert!(rc < release);
        }
        assert_eq!(choose("25.12.6", [None, Some("../x".into()), None]), None);
        assert_eq!(
            choose("25.12.6", [None, Some("25.12.6".into()), None]),
            None
        );
    }
}
