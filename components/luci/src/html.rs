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
    let bytes = raw.as_bytes();
    let Some(first) = bytes
        .iter()
        .position(|&b| matches!(b, b'&' | b'<' | b'>' | b'"' | b'\''))
    else {
        return raw.to_owned();
    };
    let mut out = String::with_capacity(raw.len() + 8);
    let mut start = 0;
    let mut i = first;
    while i < bytes.len() {
        let replacement = match bytes[i] {
            b'&' => "&amp;",
            b'<' => "&lt;",
            b'>' => "&gt;",
            b'"' => "&quot;",
            b'\'' => "&#39;",
            _ => {
                i += 1;
                continue;
            }
        };
        if start < i {
            out.push_str(&raw[start..i]);
        }
        out.push_str(replacement);
        i += 1;
        start = i;
    }
    if start < raw.len() {
        out.push_str(&raw[start..]);
    }
    out
}
