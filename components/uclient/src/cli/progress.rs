//! One-second foreground progress. Quiet transfers do not arm an observer.
use std::io::Write;
use std::time::Instant;

fn width() -> usize {
    let tty = rustix::termios::tcgetwinsize(rustix::stdio::stderr())
        .ok()
        .map(|w| w.ws_col as usize);
    tty.filter(|n| *n != 0)
        .or_else(|| std::env::var("COLUMNS").ok()?.parse().ok())
        .filter(|n| (2..30000).contains(n))
        .unwrap_or(80)
}

pub(super) fn meter(name: String, offset: u64, length: Option<u64>) -> Box<dyn FnMut(u64)> {
    let start = Instant::now();
    let mut last_bytes = 0;
    let mut change = 0;
    let mut stalled = 0;
    let mut display = String::new();
    let width = width().saturating_sub(49);
    Box::new(move |bytes| {
        use std::fmt::Write as _;
        let elapsed = start.elapsed().as_secs();
        if elapsed == 0 && (bytes == 0 || !length.is_some_and(|len| len <= bytes)) {
            return;
        }
        let now = offset.saturating_add(bytes);
        let total = offset.saturating_add(length.unwrap_or(0));
        display.clear();
        let _ = write!(display, "\r{name:<20.20}");
        if total > 0 && length.is_some() {
            let ratio = |scale: usize| {
                (u128::from(now.min(total)) * scale as u128 / u128::from(total)) as usize
            };
            let _ = write!(display, "{:4}%", ratio(100));
            if width > 0 {
                let stars = ratio(width);
                display.push_str(" |");
                display.extend(std::iter::repeat_n('*', stars));
                display.extend(std::iter::repeat_n(' ', width - stars));
                display.push('|');
            }
        }
        let mut size = now;
        let mut scale = 0;
        while size >= 100000 || (scale == 0 && total >= 1 << 22) {
            size >>= 10;
            scale += 1;
        }
        let _ = write!(display, "{size:6}{}", char::from(b" kMGTPEZY"[scale]));
        if bytes != last_bytes {
            if elapsed - change >= 5 {
                stalled += elapsed - change;
            }
            last_bytes = bytes;
            change = elapsed;
        }
        if elapsed - change >= 5 {
            display.push_str("  - stalled -");
        } else if let Some(len) = length.filter(|_| bytes > 0) {
            let eta = (u128::from(len.saturating_sub(bytes)) * u128::from(elapsed - stalled)
                / u128::from(bytes))
            .min(3_599_999);
            let _ = write!(
                display,
                "{:3}:{:02}:{:02} ETA",
                eta / 3600,
                eta / 60 % 60,
                eta % 60
            );
        } else {
            display.push_str(" --:--:-- ETA");
        }
        let _ = std::io::stderr().write_all(display.as_bytes());
    })
}
