//! Match the two shipped log views, not an idealized syslog query language.
//! System facility/level tests are substring searches over the whole display
//! line. Kernel thresholds use the numeric comparison, not the label's prose.

/// The original numeric input uses Number.parseInt on its DOM value.
pub(super) fn row_limit(value: &str) -> Option<i32> {
    let value = value.trim_start();
    let digits = value.strip_prefix(['-', '+']).unwrap_or(value);
    let len = digits.bytes().take_while(u8::is_ascii_digit).count();
    if len == 0 {
        return None;
    }
    value[..value.len() - digits.len() + len]
        .parse::<f64>()
        .ok()
        .filter(|n| n.is_finite())
        .map(|n| n as i32)
}

#[derive(Default)]
pub(super) struct Text {
    pub needle: String,
    pub inverted: bool,
}

impl Text {
    fn accepts(&self, line: &str) -> bool {
        line.contains(&self.needle) != self.inverted
    }
}

pub(super) struct System {
    pub facility: Text,
    pub severity: Text,
    pub text: Text,
}

impl System {
    pub fn accepts(&self, line: &str) -> bool {
        self.facility.accepts(line) && self.severity.accepts(line) && self.text.accepts(line)
    }
}

#[derive(Default)]
pub(super) struct Kernel {
    pub start: Option<f64>,
    pub end: Option<f64>,
    pub invert_time: bool,
    pub level: u32,
    pub invert_level: bool,
    pub descending: bool,
    pub text: Text,
}

fn digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn seconds(line: &str) -> Option<f64> {
    let (head, _) = line.strip_prefix('[')?.split_once(']')?;
    let n = head.trim_start();
    if n.split_once('.')
        .map_or_else(|| digits(n), |(a, b)| digits(a) && digits(b))
    {
        n.parse().ok()
    } else {
        None
    }
}

impl Kernel {
    fn select<'a>(&self, line: &'a str) -> Option<&'a str> {
        let (tag, body) = line.strip_prefix('<')?.split_once('>')?;
        // Untagged and <c> continuation lines do not survive the original
        // severity predicate, even with an inverted filter.
        if !tag.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            return None;
        }
        let digits = tag.bytes().take_while(u8::is_ascii_digit).count();
        let level = tag[..digits].parse::<u32>().ok()?;
        if (level >= self.level) == self.invert_level {
            return None;
        }
        if self.start.is_some() || self.end.is_some() {
            let when = seconds(body)?;
            let inside = self.start.is_none_or(|a| when >= a) && self.end.is_none_or(|b| when <= b);
            if inside == self.invert_time {
                return None;
            }
        }
        (self.text.needle.is_empty() || self.text.accepts(body)).then_some(body)
    }

    pub fn lines<'a>(&self, input: &'a str) -> Vec<&'a str> {
        let mut lines = input
            .trim()
            .split('\n')
            .filter_map(|s| self.select(s))
            .collect::<Vec<_>>();
        if self.descending {
            lines.reverse();
        }
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const INPUT: &str = "<0>[  0] start\n<7>[  1.1] debug\n<c>more\n<1>untimed\n<3>[  2] text\n<2>[  2.] incomplete\nnot tagged";
    #[test]
    fn row_limit_uses_the_original_decimal_prefix() {
        for (input, expected) in [
            ("", None),
            ("0", Some(0)),
            ("15", Some(15)),
            ("1000", Some(1000)),
            ("-3", Some(-3)),
            ("7.8", Some(7)),
            ("1e3", Some(1)),
            ("1E-3", Some(1)),
            (".5", None),
            ("2147483648", Some(i32::MAX)),
        ] {
            assert_eq!(row_limit(input), expected);
        }
    }

    #[test]
    fn default_time_filter_differs_from_explicitly_cleared_time_fields() {
        let mut f = Kernel {
            start: Some(0.),
            ..Default::default()
        };
        assert_eq!(
            f.lines(INPUT),
            ["[  0] start", "[  1.1] debug", "[  2] text"]
        );
        f.start = None;
        assert_eq!(f.lines(INPUT).len(), 5);
        f.level = 3;
        assert_eq!(f.lines(INPUT), ["[  1.1] debug", "[  2] text"]);
        f.invert_level = true;
        f.descending = true;
        assert_eq!(
            f.lines(INPUT),
            ["[  2.] incomplete", "untimed", "[  0] start"]
        );
    }
    #[test]
    fn inverted_closed_interval_excludes_missing_times_and_empty_kernel_text_is_neutral() {
        let mut f = Kernel {
            start: Some(1.1),
            end: Some(2.),
            ..Default::default()
        };
        f.text.inverted = true;
        assert_eq!(f.lines(INPUT), ["[  1.1] debug", "[  2] text"]);
        f.invert_time = true;
        assert_eq!(f.lines(INPUT), ["[  0] start"]);
        f.text.needle = "start".into();
        assert!(f.lines(INPUT).is_empty());
    }
    #[test]
    fn system_filters_match_inside_message_and_not_any_rejects_every_line() {
        let mut filter = System {
            facility: Text {
                needle: "daemon.".into(),
                inverted: false,
            },
            severity: Text {
                needle: ".err".into(),
                inverted: false,
            },
            text: Text::default(),
        };
        assert!(filter.accepts("kern.info: daemon.err"));
        filter.text.inverted = true;
        assert!(!filter.accepts("daemon.err: marker"));
        filter.text = Text::default();
        filter.facility = Text {
            needle: String::new(),
            inverted: true,
        };
        assert!(!filter.accepts("daemon.err: marker"));
    }
}
