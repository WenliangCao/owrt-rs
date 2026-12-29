//! The route grants no extra access. Project just the identifiers and
//! configured bands of devices readable by this session, never interfaces,
//! credentials, or an unprivileged copy of the wireless package.
use crate::{
    bus::{Call, object, string},
    page::{Page, escape},
    session::Session,
};
use owrt_ubus::json::Json;

pub const PATH: &str = "admin/status/channel_analysis";

fn radios(package: &Json) -> Json {
    let Some(Json::Object(sections)) = package.get("values") else {
        return Json::Array(vec![]);
    };
    let mut devices: Vec<_> = sections
        .iter()
        .filter_map(|(name, section)| {
            if section.get(".type")?.as_str()? != "wifi-device" || name.is_empty() {
                return None;
            }
            let index = match section.get(".index") {
                Some(Json::Int(i)) => *i,
                _ => i64::MAX,
            };
            let band = match section.get("band").and_then(Json::as_str) {
                Some("2g") => 2,
                Some("5g") => 5,
                Some("6g") => 6,
                _ => 0,
            };
            Some((
                index,
                object([("device", string(name)), ("band", Json::Int(band))]),
            ))
        })
        .collect();
    devices.sort_by_key(|(index, _)| *index);
    Json::Array(devices.into_iter().map(|(_, device)| device).collect())
}

pub fn view(page: &Page<'_>, bus: &mut impl Call, session: &Session) -> String {
    let config = session
        .invoke(
            bus,
            "uci",
            "get",
            [
                ("config", string("wireless")),
                ("type", string("wifi-device")),
            ],
        )
        .unwrap_or(Json::Null);
    let labels = Json::Object(
        [
            "Signal",
            "SSID",
            "Channel",
            "Channel Width",
            "Mode",
            "BSSID",
            "Starting wireless scan...",
            "No data",
            "hidden",
            "dBm",
        ]
        .into_iter()
        .map(|key| {
            let text = match key {
                // The placeholder belongs to the shared LuCI table, not this view.
                "No data" => page.lang.context(key, "empty table placeholder"),
                _ => page.lang.tr(key),
            };
            (key.to_owned(), string(text))
        })
        .collect(),
    );
    format!(
        r#"<div id="view" data-channel="{}" data-labels="{}"><div class="view-card"><div class="cbi-title-section"><h2 class="cbi-title-field">{}</h2><div class="cbi-title-buttons"><button class="cbi-button cbi-button-edit"><svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M14 8a6 6 0 1 1-1.4-3.85L14 5.5M14 1.5v4h-4"/></svg>{}</button></div></div><div id="channel-panels"><p class="empty-state" role="status" aria-busy="true" data-unavailable="{}" data-empty="{}">{}</p></div></div></div>"#,
        escape(&radios(&config).to_compact()),
        escape(&labels.to_compact()),
        page.t("Channel Analysis"),
        page.t("Refresh Channels"),
        page.label(
            "No channel list available. Check the radio status or try again.",
            "未获取到可用信道，请检查无线设备状态或重新扫描。"
        ),
        page.label(
            "No radio configuration available.",
            "未读取到无线设备配置。"
        ),
        page.label("Reading channels…", "正在读取信道…"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use owrt_ubus::json::parse;
    #[test]
    fn configured_order_includes_disabled_radios_but_not_interface_options() {
        let package=parse(r#"{"values":{"wifi1":{".type":"wifi-device",".index":2,"band":"5g","disabled":"1","private":"omit"},"ap":{".type":"wifi-iface","key":"omit"},"wifi0":{".type":"wifi-device",".index":0,"band":"2g"}}}"#).unwrap();
        assert_eq!(
            radios(&package).to_compact(),
            r#"[{"device":"wifi0","band":2},{"device":"wifi1","band":5}]"#
        );
        assert_eq!(radios(&Json::Null).to_compact(), "[]");
    }
}
