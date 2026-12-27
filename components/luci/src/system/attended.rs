//! The router supplies its own inventory; only the browser communicates
//! with the selected image service. Do not expose an arbitrary RPC proxy.
use super::{package, rows::Rows, text};
use crate::{
    bus::{Call, object, string},
    cgi::Status,
    page::{Page, escape},
    session::Session,
};
use owrt_ubus::json::Json;

pub const PATH: &str = "admin/system/attendedsysupgrade/overview";

fn required<'a>(row: &'a Json, key: &str) -> Result<&'a str, Status> {
    text(row, key)
        .filter(|s| !s.is_empty())
        .ok_or(Status::Unavailable)
}

fn first<'a>(rows: &'a Rows, kind: &str, name: &str) -> Option<&'a Json> {
    rows.iter()
        .find(|(_, v)| text(v, ".type") == Some(kind))
        .and_then(|(_, v)| v.get(name))
}

fn model(board: Json, inventory: Json, config: Json, efi: bool) -> Result<Json, Status> {
    let rows = Rows::new(config)?;
    let release = board.get("release").ok_or(Status::Unavailable)?;
    let version = required(release, "version")?;
    let revision = required(release, "revision")?;
    let target = required(release, "target")?;
    let profile = required(&board, "board_name")?;
    let filesystem = required(&board, "rootfs_type")?;
    let server = first(&rows, "server", "url")
        .and_then(Json::as_str)
        .unwrap_or_default()
        .trim_end_matches('/');
    let advanced = first(&rows, "client", "advanced_mode")
        .cloned()
        .unwrap_or(Json::Int(0));
    let Json::Object(reply) = inventory else {
        return Err(Status::Unavailable);
    };
    let packages = reply
        .into_iter()
        .find_map(|(k, v)| (k == "packages" && matches!(v, Json::Object(_))).then_some(v))
        .ok_or(Status::Unavailable)?;
    let client = text(&packages, "luci-app-attendedsysupgrade").unwrap_or("undefined");
    let mut fields = vec![
        ("client".into(), string(format!("luci/{client}"))),
        ("packages".into(), packages),
        ("profile".into(), string(profile)),
        ("target".into(), string(target)),
        ("version".into(), string(version)),
        ("diff_packages".into(), Json::Bool(true)),
        ("filesystem".into(), string(filesystem)),
    ];
    if let Some(size) = rows
        .iter()
        .find(|(name, _)| *name == "owut")
        .and_then(|(_, row)| text(row, "rootfs_size"))
    {
        fields.push(("rootfs_size_mb".into(), string(size)));
    }
    let mut data = vec![
        ("advanced_mode".into(), advanced),
        ("url".into(), string(server)),
        (
            "branch".into(),
            string(
                version
                    .trim_end_matches("-SNAPSHOT")
                    .split('.')
                    .take(2)
                    .collect::<Vec<_>>()
                    .join("."),
            ),
        ),
        ("revision".into(), string(revision)),
        ("efi".into(), Json::Bool(efi)),
    ];
    if let Some(mirrors) = first(&rows, "server", "rebuilder") {
        data.push(("rebuilder".into(), mirrors.clone()));
    }
    data.insert(0, ("system_board".into(), board));
    Ok(object([
        ("data", Json::Object(data)),
        ("firmware", Json::Object(fields)),
    ]))
}

pub fn view(
    page: &Page,
    bus: &mut impl Call,
    s: &Session,
    writable: bool,
) -> Result<String, Status> {
    let board = s.invoke(bus, "system", "board", []).map_err(Status::Ubus)?;
    let packages = s
        .invoke(bus, "rpc-sys", "packagelist", [])
        .map_err(Status::Ubus)?;
    let config = package(bus, s, "attendedsysupgrade")?;
    let efi = s.has(bus, "file", "/sys/firmware/efi", "list")
        && s.invoke(bus, "file", "stat", [("path", string("/sys/firmware/efi"))])
            .is_ok();
    let release = board.get("release").ok_or(Status::Unavailable)?;
    let current = page
        .t("Currently running: %s - %s")
        .replacen("%s", &escape(required(release, "version")?), 1)
        .replacen("%s", &escape(required(release, "revision")?), 1);
    let kernel = board
        .get("kernel")
        .and_then(Json::as_str)
        .filter(|v| !v.is_empty())
        .map(|v| format!("Linux {} ", escape(v)))
        .unwrap_or_default();
    let info = model(board, packages, config, efi)?;
    let permitted = writable
        && s.has(bus, "cgi-io", "upload", "write")
        && s.has(bus, "file", "/tmp/firmware.bin", "write")
        && s.permits(bus, "rpc-sys", "upgrade_start");
    let available = rustix::fs::statvfs("/tmp")
        .map(|s| s.f_bavail.saturating_mul(s.f_frsize))
        .unwrap_or(0);
    let labels = Json::Object(
        [
            ("thread", "this forum thread"),
            ("init", "Received build request"),
            ("setup", "Setting up ImageBuilder"),
            ("validate-revision", "Validating revision"),
            ("validate-manifest", "Validating package selection"),
            ("hash", "Calculating package hash"),
            ("build", "Generating firmware image"),
            ("sign", "Signing images"),
            ("done", "Completed generating firmware image"),
            ("failed", "Failed to generate firmware image"),
            ("download-builder", "Downloading ImageBuilder archive"),
            ("unpack-builder", "Setting Up ImageBuilder"),
            ("version", "Version"),
            ("sha", "SHA256"),
            ("profile", "Profile"),
            ("target", "Target"),
            ("build-date", "Build Date"),
            ("filename", "Filename"),
            ("filesystem", "Filesystem"),
            ("download-file", "Download firmware image"),
            ("rebuilds", "Rebuilds"),
            ("keep", "Keep settings and retain the current configuration"),
            ("cancel", "Cancel"),
            ("install", "Install firmware image"),
            ("built", "Successfully created firmware image"),
            ("queued", "Queued..."),
            ("position", "Request in build queue position %s"),
            ("building", "Building Firmware..."),
            ("progress", "Progress: %s%% %s"),
            ("first", "First, check"),
            (
                "after",
                ".  If you don't find a solution there, then report all of the information below.",
            ),
            ("copied", "Data copied!"),
            ("paste", "Paste the contents of the clipboard to"),
            ("close", "Close"),
            ("copy", "Copy error data to clipboard..."),
            ("response", "Server response: %s"),
            ("request-data", "Request Data:"),
            ("error", "Error building the firmware image"),
            ("download", "Download"),
            ("downloading", "Downloading..."),
            (
                "download-info",
                "Downloading firmware from server to browser",
            ),
            ("uploading", "Uploading..."),
            ("upload-info", "Uploading firmware from browser to device"),
            ("checksum", "Wrong checksum"),
            (
                "mismatch",
                "Error during download of firmware. Please try again",
            ),
            ("installing", "Installing..."),
            ("installing-info", "Installing the sysupgrade image..."),
            (
                "reboot",
                "Once the image is written, the system will reboot.",
            ),
            (
                "wait",
                "This should take at least a minute, so please wait for the login screen.",
            ),
            ("warning", "While you are waiting, do not unpower device!"),
            (
                "prepare",
                page.label("Preparing build request…", "正在准备构建请求…"),
            ),
            ("pause", "Pause live updates"),
            ("resume", "Resume live updates"),
            ("check", page.label("Check for updates", "检查更新")),
            ("searching", page.label("Checking…", "检查中…")),
            (
                "select",
                page.label("Select firmware version", "选择固件版本"),
            ),
            (
                "defaults",
                page.label(
                    "Use defaults for the safest update",
                    "建议保留默认设置以降低升级风险。",
                ),
            ),
            ("connection", "Error connecting to upgrade server"),
            (
                "unreachable",
                "Could not reach API at \"%s\". Please try again later.",
            ),
            ("installed", "[installed] %s"),
            ("board", "Board Name / Profile"),
            ("packages", "Packages"),
            ("available", "New firmware upgrade available"),
            ("current", "Currently running: %s - %s"),
            ("request", "Request firmware image"),
            ("none", "No upgrade available"),
            ("latest", page.label("Up to date", "已是最新固件")),
            (
                "retry",
                page.label(
                    "Check again after closing the dialog",
                    "关闭对话框后请重新检查",
                ),
            ),
            ("failure", page.label("Request failed", "请求失败")),
            ("denied", "Permission denied"),
        ]
        .into_iter()
        .map(|(key, value)| (key.to_owned(), string(page.lang.tr(value))))
        .collect(),
    );
    Ok(format!(r#"<div id="view" data-attended="{}" data-labels="{}" data-token="{}" data-free="{available}" data-late="{}"{}><h2>{}</h2><p>{}</p><p>{}</p><div class="firmware-version"><div><span class="firmware-release">{current}</span><small>{kernel}<span role="status"></span></small></div><button class="btn cbi-button cbi-button-positive important" data-asu="search"><svg aria-hidden="true" viewBox="0 0 16 16" width="13" height="13" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"><path d="M13 5a5.6 5.6 0 1 0 0 6M13 1.8V5H9.8"/></svg><span>{}</span></button></div></div>"#,
        escape(&info.to_compact()),escape(&labels.to_compact()),escape(&s.token),page.t("Device unreachable! Still waiting for device..."),if permitted{" data-install"}else{""},
        page.t("Attended Sysupgrade"),page.t("The attended sysupgrade service allows to upgrade vanilla and custom firmware images easily."),
        page.t("This is done by building a new firmware on demand via an online service."),page.label("Check for updates", "检查更新")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use owrt_ubus::json::parse;
    const BOARD: &str = r#"{"rootfs_type":"squashfs","board_name":"ax","release":{"version":"25.12-SNAPSHOT","revision":"r10-test","target":"soc/family"}}"#;
    const PACKAGES: &str = r#"{"packages":{"luci-app-attendedsysupgrade":"1","extra":"2"}}"#;
    const CONFIG: &str = r#"{
        "second":{".name":"second",".type":"server",".index":3,"url":"https://other.invalid","rebuilder":["hidden"]},
        "own":{".name":"own",".type":"server",".index":1,"url":"https://asu.invalid///"},
        "options":{".name":"options",".type":"client",".index":2,"advanced_mode":"1","other":"hidden"},
        "owut":{".name":"owut",".type":"owut",".index":4,"rootfs_size":"128","repository":"hidden"}
    }"#;
    #[test]
    fn first_section_wins_even_when_an_option_is_missing() {
        let got = model(
            parse(BOARD).unwrap(),
            parse(PACKAGES).unwrap(),
            parse(CONFIG).unwrap(),
            true,
        )
        .unwrap();
        let data = got.get("data").unwrap();
        let firmware = got.get("firmware").unwrap();
        assert_eq!(text(data, "url"), Some("https://asu.invalid"));
        assert_eq!(text(data, "branch"), Some("25.12"));
        assert_eq!(text(data, "advanced_mode"), Some("1"));
        assert!(data.get("rebuilder").is_none());
        assert_eq!(data.get("efi"), Some(&Json::Bool(true)));
        assert_eq!(text(firmware, "rootfs_size_mb"), Some("128"));
        assert_eq!(text(firmware, "client"), Some("luci/1"));
        assert_eq!(text(firmware, "target"), Some("soc/family"));
        assert!(!got.to_compact().contains("hidden"));
    }
    #[test]
    fn no_build_context_without_board_or_package_inventory() {
        for (board, packages) in [
            ("{}", PACKAGES),
            (BOARD, "{}"),
            (BOARD, r#"{"packages":[]}"#),
        ] {
            assert!(
                model(
                    parse(board).unwrap(),
                    parse(packages).unwrap(),
                    parse(CONFIG).unwrap(),
                    false
                )
                .is_err()
            );
        }
    }
}
