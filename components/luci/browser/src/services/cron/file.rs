//! A projected list over the file editor. Only the selected physical line and
//! its explicitly tagged note may change. The CGI still normalizes the file.
use std::ops::Range;

pub(super) const OFF: &str = "# luci-rs-off: ";
const NOTE: &str = "# luci-rs-note: ";

pub(super) struct Job<'a> {
    pub start: usize,
    pub on: bool,
    pub when: &'a str,
    pub command: &'a str,
    pub note: &'a str,
    lines: Range<usize>,
}

// The quick form only handles five numeric fields. Keep aliases, names,
// environment lines and other cron dialects in the original file editor.
fn valid(field: &str, min: u8, max: u8) -> bool {
    let number = |s: &str| {
        if s.is_empty() || !s.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        s.parse::<u8>().ok()
    };
    let value = |s: &str| number(s).filter(|n| (min..=max).contains(n));
    field.split(',').all(|part| {
        let (base, step) = match part.split_once('/') {
            Some((base, step)) if number(step).is_some_and(|n| n > 0) => (base, true),
            Some(_) => return false,
            None => (part, false),
        };
        if base == "*" {
            true
        } else if let Some((lo, hi)) = base.split_once('-') {
            value(lo).zip(value(hi)).is_some_and(|(a, b)| a <= b)
        } else {
            !step && value(base).is_some()
        }
    })
}

fn split(line: &str) -> Option<(&str, &str)> {
    let mut rest = line.trim_start_matches([' ', '\t']);
    let start = line.len() - rest.len();
    for (min, max) in [(0, 59), (0, 23), (1, 31), (1, 12), (0, 6)] {
        let (field, tail) = rest.split_once([' ', '\t'])?;
        if !valid(field, min, max) {
            return None;
        }
        rest = tail.trim_start_matches([' ', '\t']);
    }
    let when = line[start..line.len() - rest.len()].trim_end();
    (!rest.is_empty()).then_some((when, rest))
}

pub(super) fn jobs(source: &str) -> impl Iterator<Item = Job<'_>> {
    let mut cursor = 0;
    let mut previous = None;
    source.split_inclusive('\n').filter_map(move |raw| {
        let start = cursor;
        cursor += raw.len();
        let line = raw.trim_end_matches(['\n', '\r']);
        let note = previous.take();
        if let Some(text) = line.strip_prefix(NOTE) {
            previous = Some((start, text));
            return None;
        }
        let off = line.strip_prefix(OFF);
        let (when, command) = split(off.unwrap_or(line))?;
        let (first, note) = note.unwrap_or((start, ""));
        Some(Job {
            start,
            on: off.is_none(),
            when,
            command,
            note,
            lines: first..cursor,
        })
    })
}

pub(super) fn change(source: &str, start: usize, delete: bool) -> Option<String> {
    let job = jobs(source).find(|j| j.start == start)?;
    let mut next = source.to_owned();
    if delete {
        next.replace_range(job.lines, "");
    } else if job.on {
        next.insert_str(start, OFF);
    } else {
        next.replace_range(start..start + OFF.len(), "");
    }
    Some(next)
}

pub(super) fn add(source: &str, when: &str, command: &str, note: &str) -> Option<String> {
    if [when, command, note]
        .iter()
        .any(|s| s.contains(['\r', '\n', '\0']))
    {
        return None;
    }
    let (when, command, note) = (when.trim(), command.trim(), note.trim());
    let line = format!("{when} {command}");
    if command.is_empty() || split(&line) != Some((when, command)) {
        return None;
    }
    let mut next = source.to_owned();
    if !next.is_empty() && !next.ends_with('\n') {
        next.push('\n');
    }
    // A detached marker at EOF must not become the new job's note.
    if next
        .lines()
        .next_back()
        .is_some_and(|line| line.starts_with(NOTE))
    {
        next.push('\n');
    }
    if !note.is_empty() {
        next.push_str(NOTE);
        next.push_str(note);
        next.push('\n');
    }
    next.push_str(&line);
    next.push('\n');
    Some(next)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_lines_and_duplicate_commands_round_trip_without_reformatting() {
        let before = "# 普通行\n# 0 3 * * * hidden\nSHELL=/bin/sh\n@reboot fixture\n\n";
        let same = "  0\t3 * * *  : # a&b 'test'";
        let src = format!("{before}{same}\r\n{same}");
        let list: Vec<_> = jobs(&src).collect();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].note, "");
        assert_eq!(list[1].command, ": # a&b 'test'");
        let second = list[1].start;
        let off = change(&src, second, false).unwrap();
        assert_eq!(off, format!("{before}{same}\r\n# luci-rs-off: {same}"));
        assert!(!jobs(&off).last().unwrap().on);
        assert_eq!(change(&off, second, false), Some(src.clone()));
        assert_eq!(
            change(&off, second, true),
            Some(format!("{before}{same}\r\n"))
        );
        assert!(change(&src, 0, false).is_none());
        assert!(change(&src, second + 1, true).is_none());
    }

    #[test]
    fn tagged_notes_follow_only_the_immediately_adjacent_job() {
        let src = "# 维护\n# luci-rs-note: unbound\n\n# untouched\n";
        let updated = add(src, " */5 0,3-9 * 1-10/2 0-6 ", " : # x   y ", "测试 <b>").unwrap();
        let job = jobs(&updated).next().unwrap();
        assert_eq!(job.when, "*/5 0,3-9 * 1-10/2 0-6");
        assert_eq!(job.command, ": # x   y");
        assert_eq!(job.note, "测试 <b>");
        assert_eq!(change(&updated, job.start, true).unwrap(), src);
        assert_eq!(
            add("# x", "0 0 * * *", ":", "").unwrap(),
            "# x\n0 0 * * * :\n"
        );
    }

    #[test]
    fn orphaned_note_at_end_never_owns_a_new_command() {
        let src = "# luci-rs-note: left by a raw edit\n";
        let updated = add(src, "0 3 * * *", ":", "").unwrap();
        let job = jobs(&updated).next().unwrap();
        assert!(job.note.is_empty());
        assert_eq!(
            change(&updated, job.start, true).unwrap(),
            format!("{src}\n")
        );
    }

    #[test]
    fn reject_invalid_quick_fields_and_multiline_edits() {
        let s = "0 0 * * *";
        for bad in [
            "",
            "* * * *",
            "* * * * * extra",
            "60 0 * * *",
            "* 24 * * *",
            "0 0 0 * *",
            "* * * 13 *",
            "* * * * 7",
            "*/0 * * * *",
            "* 6-1 * * *",
            "0 0 1,,5 * *",
            "0 0 1 * 2/3",
            "0 0 * * *\n",
            "@daily",
        ] {
            assert!(add("", bad, ":", "").is_none(), "{bad}");
        }
        for bad in ["foo\0", "foo\nbar", "\rfoo"] {
            assert!(add("", s, bad, "").is_none());
            assert!(add("", s, ":", bad).is_none());
        }
        assert!(add("", s, " ", "").is_none());
    }
}
