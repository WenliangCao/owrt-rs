//! LuCI LMO data compatibility. Read the big-endian index in place and never
//! execute the embedded plural expression. Catalogues are data, not Lua.

use crate::{config::valid_language, plural::Rule};
use owrt_ubus::json::Json;
use std::{borrow::Cow, fs, io::Read, path::Path};

pub(crate) use crate::key::key;

/// cbi.js trimws: trim the edges, then collapse only space, LF and tab.
/// This normalization affects lookup keys, never untranslated output.
fn msgid(text: &str) -> Cow<'_, str> {
    let s = text.trim_matches(|c: char| c == '\u{feff}' || c != '\u{85}' && c.is_whitespace());
    if !s.contains(['\t', '\n']) && !s.contains("  ") {
        return Cow::Borrowed(s);
    }
    let mut result = String::with_capacity(s.len());
    for word in s.split([' ', '\t', '\n']).filter(|word| !word.is_empty()) {
        if !result.is_empty() {
            result.push(' ');
        }
        result.push_str(word);
    }
    Cow::Owned(result)
}

fn number(bytes: &[u8]) -> u32 {
    u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

struct Lmo {
    data: Vec<u8>,
    index: usize,
}
impl Lmo {
    fn parse(mut data: Vec<u8>) -> Option<Self> {
        let end = data.len().checked_sub(4)?;
        let index = number(&data[end..]) as usize;
        data.truncate(end);
        let rows = data.get(index..)?;
        if !rows.len().is_multiple_of(16)
            || !rows
                .as_chunks::<16>()
                .0
                .iter()
                .map(|r| number(r))
                .is_sorted()
        {
            return None;
        }
        Some(Self { data, index })
    }
    fn value(&self, row: &[u8]) -> Option<&str> {
        let start = number(&row[8..]) as usize;
        let size = number(&row[12..]) as usize;
        std::str::from_utf8(
            self.data
                .get(..self.index)?
                .get(start..start.checked_add(size)?)?,
        )
        .ok()
    }
    fn lookup(&self, id: u32) -> Option<&str> {
        let (rows, _) = self.data[self.index..].as_chunks::<16>();
        let i = rows.binary_search_by_key(&id, |row| number(row)).ok()?;
        self.value(&rows[i])
    }
}

pub struct Catalog {
    pub lang: String,
    tables: Vec<Lmo>,
    plural_rule: Option<Rule>,
}

impl Catalog {
    pub fn read(lang: String) -> Self {
        Self::read_from(lang, Path::new("/usr/lib/lua/luci/i18n"))
    }

    fn read_from(lang: String, directory: &Path) -> Self {
        let paths = fs::read_dir(directory)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path());
        Self::read_paths(lang, paths)
    }

    fn read_paths(lang: String, files: impl IntoIterator<Item = std::path::PathBuf>) -> Self {
        let mut tables = Vec::new();
        if valid_language(&lang) {
            let suffix = format!(".{lang}.lmo");
            let mut remaining = 1 << 20;
            for path in files {
                if !path
                    .file_name()
                    .is_some_and(|name| name.to_string_lossy().ends_with(&suffix))
                {
                    continue;
                }
                let Ok(input) = fs::File::open(path) else {
                    continue;
                };
                let mut bytes = Vec::new();
                if input.take(remaining + 1).read_to_end(&mut bytes).is_err()
                    || bytes.len() as u64 > remaining
                {
                    break;
                }
                remaining -= bytes.len() as u64;
                if let Some(table) = Lmo::parse(bytes) {
                    tables.push(table);
                }
            }
            // LuCI's loader prepends each archive as it reads the directory.
            // This order affects lookup precedence and the browser's stream.
            tables.reverse();
        }
        Self::from_tables(lang, tables)
    }

    fn from_tables(lang: String, tables: Vec<Lmo>) -> Self {
        // The first archive carrying a rule wins, even if its rule is invalid.
        let plural_rule = tables
            .iter()
            .find_map(|table| table.lookup(0))
            .and_then(Rule::parse);
        Self {
            lang,
            tables,
            plural_rule,
        }
    }

    pub fn tr<'a>(&'a self, text: &'a str) -> &'a str {
        // The LuCI browser hashes a trimmed msgid but keeps the original
        // text on a miss (notably the verdict map separator " or ").
        let id = key(&msgid(text));
        // LMO index zero contains plural metadata, not visible text.
        if id == 0 {
            return text;
        }
        self.tables
            .iter()
            .find_map(|table| table.lookup(id))
            .unwrap_or_else(|| {
                if self.lang.starts_with("zh") {
                    match text {
                        "Device overview" => "设备概览",
                        "Ports" => "网口",
                        "Interfaces" => "接口",
                        "Clients" => "终端",
                        "Leases" => "租约",
                        "Details" => "详情",
                        "No physical ports reported" => "未上报物理网口",
                        "Unknown client" => "未知终端",
                        "Internet throughput" => "互联网实时吞吐",
                        "Interface throughput" => "接口实时吞吐",
                        "Physical ports" => "物理网口",
                        "No counters" => "未上报统计",
                        "Collecting real-time throughput..." => "正在读取实时速率…",
                        "No interface counters available" => "暂无接口流量统计",
                        "Upload" => "上传",
                        "Download" => "下载",
                        "Peak" => "峰值",
                        "Window" => "时间范围",
                        "Samples" => "采样数",
                        "Network device" => "网络设备",
                        "Lease data unavailable" => "暂时无法读取租约",
                        "No active leases found" => "暂无活动租约",
                        "No matches found" => "没有匹配的页面",
                        "Pause live updates" => "暂停实时刷新",
                        "Resume live updates" => "恢复实时刷新",
                        "Live updates paused. Showing the last snapshot." => "实时刷新已暂停，当前显示为历史快照",
                        "Resume" => "恢复",
                        "Active DHCP lease" => "活动 DHCP 租约",
                        "Active DHCP leases" => "活动 DHCP 租约",
                        "All" => "全部",
                        "Client filters" => "终端筛选",
                        "Close" => "关闭",
                        "Connected" => "已连接",
                        "DHCP lease" => "DHCP 租约",
                        "DHCP lease data does not prove the device is online." => "租约不能证明终端仍在线。",
                        "DHCP leases" => "DHCP 租约",
                        "DHCP leases do not prove a device is online." => "租约不能证明终端仍在线。",
                        "Device" => "设备",
                        "Edges show reported interface membership. Clients without a reported interface are placed by their IPv4 subnet. No physical client attachment or online status is inferred." => "连线表示已上报的接口归属，未上报接口的终端按 IPv4 子网归类，无法确定终端的物理接入位置或在线状态。",
                        "IP address" => "IP 地址",
                        "Interface" => "接口",
                        "Interface membership is reported by the network configuration." => "接口归属来自当前网络配置。",
                        "Lease" => "租约",
                        "Legend" => "图例",
                        "Link up" => "链路正常",
                        "MAC address" => "MAC 地址",
                        "Network interface" => "网络接口",
                        "Expand" => "展开",
                        "Collapse" => "折叠",
                        "Reset view" => "归位",
                        "Zoom in" => "放大",
                        "Zoom out" => "缩小",
                        "No active DHCP leases" => "暂无活动 DHCP 租约",
                        "No interface reported" => "未上报接口",
                        "No link" => "无链路",
                        "No matching clients" => "没有匹配的终端",
                        "No matching topology nodes" => "没有匹配的拓扑节点",
                        "No reported network" => "未上报网络",
                        "No topology data available" => "暂无拓扑数据",
                        "Open DHCP leases" => "打开 DHCP 租约",
                        "Port" => "网口",
                        "Port membership comes from the current network configuration snapshot." => "网口归属来自当前网络配置。",
                        "Router" => "路由器",
                        "Search device, IP or MAC" => "搜索设备、IP 或 MAC",
                        "Search devices, ports or IP" => "搜索设备、网口或 IP",
                        "Topology" => "拓扑图",
                        "Topology filters" => "拓扑筛选",
                        "Values come from current network and DHCP snapshots." => "数据来自当前网络及 DHCP 快照。",
                        "Visible" => "可见",
                        "Summary" => "概要",
                        "DHCP interface" => "DHCP 接口",
                        "Speed" => "速率",
                        "Zones" => "区域",
                        "Networks" => "网络",
                        _ => text,
                    }
                } else {
                    text
                }
            })
    }

    pub fn context<'a>(&'a self, text: &'a str, context: &str) -> &'a str {
        let id = key(&format!("{}\u{1}{}", msgid(context), msgid(text)));
        self.tables
            .iter()
            .find_map(|table| table.lookup(id))
            .unwrap_or(text)
    }

    /// Use the installed rule only for lookup. On a miss LuCI falls back
    /// to the original English singular/plural independently of locale.
    #[cfg(test)]
    pub fn plural<'a>(&'a self, count: usize, singular: &'a str, plural: &'a str) -> &'a str {
        self.plural_context(count, singular, plural, "")
    }

    pub fn plural_context<'a>(
        &'a self,
        count: usize,
        singular: &'a str,
        plural: &'a str,
        context: &str,
    ) -> &'a str {
        let index = self
            .plural_rule
            .as_ref()
            .and_then(|rule| rule.index(count))
            .unwrap_or(u8::from(count != 1));
        let id = if context.is_empty() {
            key(&format!("{}\u{2}{index}", msgid(singular)))
        } else {
            key(&format!(
                "{}\u{1}{}\u{2}{index}",
                msgid(context),
                msgid(singular)
            ))
        };
        self.tables
            .iter()
            .find_map(|table| table.lookup(id))
            .unwrap_or(if count == 1 { singular } else { plural })
    }

    pub fn translations(&self) -> String {
        use std::fmt::Write;
        let mut out = String::from("window.TR={");
        for table in &self.tables {
            for row in table.data[table.index..].as_chunks::<16>().0 {
                if let Some(value) = table.value(row) {
                    let _ = write!(
                        out,
                        "\"{:08x}\":{},",
                        number(row),
                        Json::Str(value.into()).to_compact()
                    );
                }
            }
        }
        out.push_str("};");
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lookup_keys_collapse_ascii_runs_without_eating_internal_nonbreaking_spaces() {
        assert_eq!(msgid(" \u{feff}.  If\tyou\n\nask  "), ". If you ask");
        assert_eq!(msgid("A\u{a0}B\rC"), "A\u{a0}B\rC");
        assert_eq!(msgid(" \t\n"), "");
        assert!(matches!(msgid(" or "), Cow::Borrowed("or")));
    }
    #[test]
    fn empty_labels_do_not_render_the_catalogue_header() {
        let mut bytes = b"nplurals=1; plural=0;".to_vec();
        let length = bytes.len() as u32;
        for n in [0, 1, 0, length, length] {
            bytes.extend_from_slice(&n.to_be_bytes());
        }
        let catalog = Catalog::from_tables("zh-cn".to_owned(), vec![Lmo::parse(bytes).unwrap()]);
        assert_eq!(catalog.tr(""), "");
        assert_eq!(catalog.tr(" \t "), " \t ");
        assert_eq!(catalog.plural(2, "one", "many"), "many");
    }
    #[test]
    fn plural_lookup_uses_first_rule_and_source_fallback_uses_english_count() {
        fn table(mut records: Vec<(u32, &str)>) -> Lmo {
            records.sort_unstable_by_key(|row| row.0);
            let mut payload = Vec::new();
            let mut index = Vec::new();
            for (id, value) in records {
                for field in [id, 1, payload.len() as u32, value.len() as u32] {
                    index.extend_from_slice(&field.to_be_bytes());
                }
                payload.extend_from_slice(value.as_bytes());
            }
            index.extend_from_slice(&(payload.len() as u32).to_be_bytes());
            payload.extend(index);
            Lmo::parse(payload).unwrap()
        }
        let first = table(vec![
            (0, "nplurals=2; plural=n > 1;"),
            (key("item\u{2}0"), "French zero or one"),
            (key("item\u{2}1"), "French plural"),
            (key("ui\u{1}item\u{2}0"), "French context zero or one"),
        ]);
        let next = table(vec![(0, "nplurals=1; plural=0;")]);
        let catalog = Catalog::from_tables("fr".into(), vec![first, next]);
        assert_eq!(catalog.plural(0, "item", "items"), "French zero or one");
        assert_eq!(catalog.plural(2, "item", "items"), "French plural");
        assert_eq!(
            catalog.plural_context(0, "item", "items", "ui"),
            "French context zero or one"
        );
        assert_eq!(
            catalog.plural_context(0, "item", "items", "missing"),
            "items"
        );
        assert_eq!(catalog.plural(1, "other item", "other items"), "other item");

        let bad = table(vec![(0, "nplurals=3; plural=;")]);
        let second = table(vec![
            (0, "nplurals=1; plural=0;"),
            (key("item\u{2}1"), "English fallback index"),
        ]);
        let catalog = Catalog::from_tables("fr".into(), vec![bad, second]);
        assert_eq!(catalog.plural(2, "item", "items"), "English fallback index");
    }

    #[test]
    fn original_catalogue_precedes_in_reverse_directory_order() {
        let mut dir = std::env::temp_dir();
        dir.push(format!(
            "owrt-luci-i18n-order-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&dir).unwrap();
        let id = key("Ordinary menu fixture");
        for name in ["z", "a", "m"] {
            let mut payload = name.as_bytes().to_vec();
            for number in [id, 1, 0, 1, 1] {
                payload.extend_from_slice(&number.to_be_bytes());
            }
            fs::write(dir.join(format!("{name}.zh-cn.lmo")), payload).unwrap();
        }
        fs::write(dir.join("ignore.en.lmo"), [0; 4]).unwrap();
        let scan = fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter_map(|name| name.strip_suffix(".zh-cn.lmo").map(str::to_owned))
            .collect::<Vec<_>>();
        let catalog = Catalog::read_from("zh-cn".to_owned(), &dir);
        // A test filesystem can happen to enumerate in reverse alphabetical
        // order. Also pin a stream where alphabetic sorting selects wrong.
        let explicit = Catalog::read_paths(
            "zh-cn".to_owned(),
            ["a", "m", "z"].map(|name| dir.join(format!("{name}.zh-cn.lmo"))),
        );
        assert_eq!(explicit.tr("Ordinary menu fixture"), "z");
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(scan.len(), 3);
        assert_eq!(catalog.tr("Ordinary menu fixture"), scan.last().unwrap());
        let mut expected = String::from("window.TR={");
        use std::fmt::Write as _;
        for label in scan.iter().rev() {
            write!(expected, "\"{id:08x}\":\"{label}\",").unwrap();
        }
        expected.push_str("};");
        assert_eq!(catalog.translations(), expected);
    }
    #[test]
    fn index_cannot_expose_trailer_or_another_entry() {
        let mut bytes = b"okay".to_vec();
        for n in [key("Test"), 1, 0, 4, 4] {
            bytes.extend_from_slice(&n.to_be_bytes());
        }
        assert_eq!(
            Lmo::parse(bytes.clone()).unwrap().lookup(key("Test")),
            Some("okay")
        );
        bytes[19] = 5;
        assert_eq!(Lmo::parse(bytes.clone()).unwrap().lookup(key("Test")), None);
        bytes[23] = 255;
        assert!(Lmo::parse(bytes).is_none());
        for len in 0..4 {
            assert!(Lmo::parse(vec![0; len]).is_none());
        }
    }
}
