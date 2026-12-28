use super::{Page, escape};
use std::fmt::Write as _;

pub(super) enum Cell {
    Text(String),
    // The original sorts the missing value, not its empty presentation.
    Missing,
    Badge(String),
    Details {
        fragments: Vec<String>,
        tooltip: String,
    },
}

impl Cell {
    pub(super) fn text(value: &str) -> Self {
        Self::Text(value.into())
    }
    fn write(self, out: &mut String) {
        match self {
            Self::Missing => {}
            Self::Text(text) => out.push_str(&escape(&text)),
            Self::Badge(text) => {
                let _ = write!(out, r#"<span class="ifacebadge">{}</span>"#, escape(&text));
            }
            Self::Details { fragments, tooltip } => {
                let _ = write!(
                    out,
                    r#"<button type="button" aria-haspopup="dialog" data-tooltip="{}">JSON"#,
                    escape(&tooltip)
                );
                // LuCI builds one text node per field. Joining them changes
                // intrinsic column widths in Chromium, even at equal text.
                // Keep the boundary without adding boxes or interpreting
                // punctuation from a value as another field.
                for part in fragments {
                    out.push_str("<!---->");
                    out.push_str(&escape(&part));
                }
                out.push_str("</button>");
            }
        }
    }
}

pub(super) struct Table<'a, 'b> {
    pub out: &'a mut String,
    pub page: &'b Page<'b>,
    pub title: &'a str,
}

impl Table<'_, '_> {
    pub(super) fn write<const N: usize>(
        self,
        headers: [&str; N],
        rows: impl Iterator<Item = [Cell; N]>,
    ) {
        self.render(headers, None, rows);
    }
    pub(super) fn routes(self, rows: impl Iterator<Item = [Cell; 7]>) {
        let headers = [
            "Device", "Target", "Gateway", "Source", "Metric", "Table", "Protocol",
        ];
        let tips = [
            "Which is used to access this %s",
            "Network and its mask that define the size of the destination",
            "The address through which this %s is reachable",
            "Network and its mask that define which source addresses use this route",
            "Quantifies the cost or distance to a destination in a way that allows routers to make informed decisions about the optimal path to forward data packets",
            "Common name or numeric ID of the %s in which this route is found",
            "The routing protocol identifier of this route",
        ];
        self.render(headers, Some(tips), rows);
    }
    fn render<const N: usize>(
        self,
        headers: [&str; N],
        tips: Option<[&str; N]>,
        rows: impl Iterator<Item = [Cell; N]>,
    ) {
        let Self { out, page, title } = self;
        let mut rows = rows.peekable();
        let populated = rows.peek().is_some();
        let _ = write!(
            out,
            r#"<table class="table" aria-label="{title}"><tr class="tr table-titles">"#
        );
        let labels = headers.map(|h| page.t(h));
        for (i, label) in labels.iter().enumerate() {
            out.push_str(r#"<th class="th" scope="col""#);
            if let Some(tips) = &tips {
                let hint = tips[i];
                let name = if headers[i] == "Table" {
                    "Table"
                } else {
                    "Target"
                };
                let _ = write!(
                    out,
                    r#" title="{}""#,
                    page.t(hint).replace("%s", &page.t(name))
                );
            }
            if populated {
                let _ = write!(
                    out,
                    r#" data-sortable-row="true"><button type="button">{label}</button></th>"#
                );
            } else {
                let _ = write!(out, ">{label}</th>");
            }
        }
        out.push_str("</tr>");
        if !populated {
            let _ = write!(
                out,
                r#"<tr class="tr placeholder"><td class="td" colspan="{N}"><em>{}</em></td></tr>"#,
                page.t("No entries available")
            );
        }
        for (i, row) in rows.enumerate() {
            let _ = write!(out, r#"<tr class="tr cbi-rowstyle-{}">"#, 1 + i % 2);
            for (title, cell) in labels.iter().zip(row) {
                let sort_key = if matches!(cell, Cell::Missing) {
                    r#" data-value="undefined""#
                } else {
                    ""
                };
                let _ = write!(out, r#"<td class="td" data-title="{title}"{sort_key}>"#);
                cell.write(out);
                out.push_str("</td>");
            }
            out.push_str("</tr>");
        }
        out.push_str("</table>");
        if populated {
            let _ = write!(
                out,
                r#"<p hidden>{}</p>"#,
                page.label("No matching entries", "没有匹配的记录")
            );
        }
    }
}
