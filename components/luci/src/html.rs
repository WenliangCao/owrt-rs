//! Text formatters shared by native pages and live browser updates.

/// LuCI's %t, in seconds.
pub fn uptime(n: i64) -> String {
    let days = if n >= 86400 {
        format!("{}d ", n / 86400)
    } else {
        String::new()
    };
    format!("{days}{}h {}m {}s", (n / 3600) % 24, (n / 60) % 60, n % 60)
}

/// Escape a value for element text or a quoted HTML attribute.
pub fn escape(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for c in raw.chars() {
        out.push_str(match c {
            '&' => "&amp;",
            '<' => "&lt;",
            '>' => "&gt;",
            '"' => "&quot;",
            '\'' => "&#39;",
            _ => {
                out.push(c);
                continue;
            }
        });
    }
    out
}
