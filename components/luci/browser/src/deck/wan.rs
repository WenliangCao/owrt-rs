//! WAN history. The link timeline uses netifd transitions and its current
//! uninterrupted uptime. Traffic totals cover only measured counter deltas.

use super::state::{Board, Point, list, num, text};
use crate::json::Json;
use std::collections::VecDeque;

const HOUR: i64 = 3600;
const DAY: i64 = 24 * HOUR;

#[derive(Default)]
struct Minute {
    start: f64,
    end: f64,
    bytes: f64,
    seconds: f64,
}

/// One bucket per observed minute, independent of the refresh frequency.
#[derive(Default)]
pub struct Usage(VecDeque<Minute>);

impl Usage {
    pub fn clear(&mut self) {
        self.0.clear();
    }

    pub fn record(&mut self, start: f64, point: Point) {
        let seconds = point.at - start;
        if seconds <= 0. {
            return;
        }
        let cutoff = point.at - DAY as f64;
        while self.0.front().is_some_and(|m| m.end <= cutoff) {
            self.0.pop_front();
        }
        if self.0.back().is_none_or(|m| start - m.start >= 60.) {
            self.0.push_back(Minute {
                start,
                ..Minute::default()
            });
        }
        if let Some(bucket) = self.0.back_mut() {
            bucket.bytes += (point.down + point.up) * seconds / 8.;
            bucket.seconds += seconds;
            bucket.end = point.at;
        }
    }

    /// Keep only whole buckets inside the last day. Never extrapolate a gap.
    pub fn total(&self) -> Option<(f64, bool)> {
        let end = self.0.back()?.end;
        let mut bytes = 0.;
        let mut seconds = 0.;
        for m in self.0.iter().filter(|m| m.start >= end - DAY as f64) {
            bytes += m.bytes;
            seconds += m.seconds;
        }
        Some((bytes, seconds >= DAY as f64 - 60.))
    }
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Hour {
    pub up: i64,
    pub down: i64,
}

impl Hour {
    pub fn class(self) -> &'static str {
        match (self.up, self.down) {
            (0, 0) => "unknown",
            (0, _) => "weak",
            (_, 1..) => "fair",
            (HOUR, _) => "good",
            _ => "partial",
        }
    }
}

#[derive(Default)]
pub struct Health {
    pub hours: [Hour; 24],
    pub reconnects: usize,
}

impl Health {
    /// Half-open intervals relative to the last full snapshot. Slot zero
    /// starts a day ago, slot 23 ends at that snapshot.
    fn include(&mut self, start: i64, end: i64, up: bool) {
        for (i, bucket) in self.hours.iter_mut().enumerate() {
            let left = i as i64 * HOUR - DAY;
            let length = (end.min(left + HOUR) - start.max(left)).max(0);
            if up {
                bucket.up += length;
            } else {
                bucket.down += length;
            }
        }
    }

    pub fn coverage(&self) -> (i64, i64) {
        self.hours
            .iter()
            .fold((0, 0), |(up, down), h| (up + h.up, down + h.down))
    }
}

fn continuous(wan: &Json) -> i64 {
    if wan.get("up") != Some(&Json::Bool(true)) {
        return 0;
    }
    num(wan, "uptime").unwrap_or(0.).clamp(0., DAY as f64) as i64
}

pub fn needs_log(board: &Board) -> bool {
    board.uplink().is_some_and(|wan| continuous(wan) < DAY)
}

pub fn health(board: &Board, wan: &Json) -> Health {
    let mut result = Health::default();
    let online = continuous(wan);
    result.include(-online, 0, true);
    let (Some(log), Some(time)) = (&board.history, num(board.base(), "time")) else {
        return result;
    };
    if online == DAY {
        return result;
    }
    let boot = -num(board.base(), "uptime").unwrap_or(DAY as f64).max(0.) as i64;
    let name = text(wan, "name");
    let mut previous = None;
    for row in list(log, "events").iter().filter_map(Json::as_array) {
        if row.get(1).and_then(Json::as_str) != Some("interface")
            || !row
                .get(2)
                .and_then(Json::as_str)
                .is_some_and(|s| s.eq_ignore_ascii_case(name))
        {
            continue;
        }
        let Some(at) = row
            .first()
            .and_then(Json::as_str)
            .and_then(super::timeline::seconds)
        else {
            continue;
        };
        let Some(Json::Bool(up)) = row.get(4) else {
            continue;
        };
        let at = at - time as i64;
        if at < boot || at > 0 {
            continue;
        }
        if let Some((start, was_up)) = previous {
            if start > at {
                // A clock step makes earlier log intervals ambiguous.
                result = Health::default();
                result.include(-online, 0, true);
            } else if was_up == *up {
                // A repeated notice is not a new session.
                continue;
            } else {
                result.include(start, at.min(-online), was_up);
                if *up && at > -DAY && start < -online {
                    result.reconnects += 1;
                }
            }
        }
        previous = Some((at, *up));
    }
    if let Some((start, false)) = previous
        && wan.get("up") == Some(&Json::Bool(false))
    {
        result.include(start, 0, false);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::parse;

    #[test]
    fn uptime_is_evidence_only_for_the_current_connection() {
        let board = Board::default();
        let wan = |t| parse(&format!(r#"{{"up":true,"uptime":{t}}}"#)).unwrap();
        let recent = health(&board, &wan(4000));
        assert_eq!(recent.hours[21].class(), "unknown");
        assert_eq!(recent.hours[22].class(), "partial");
        assert_eq!(recent.hours[23].class(), "good");
        assert_eq!(recent.coverage(), (4000, 0));
        assert_eq!(health(&board, &wan(100000)).coverage(), (DAY, 0));
    }

    #[test]
    fn only_the_selected_link_and_known_intervals_count() {
        let mut board = Board::default();
        board.ingest(parse(r#"{"hosts":[],"time":86400,"uptime":86400}"#).unwrap());
        board.history = Some(
            parse(
                r#"{"events":[
          ["1970-01-01 00:00:00","interface","wan","",true],
          ["1970-01-01 20:00:00","interface","lan","",false],
          ["1970-01-01 22:45:00","interface","wan","",false],
          ["1970-01-01 23:05:00","interface","wan","",true]]}"#,
            )
            .unwrap(),
        );
        let wan = parse(r#"{"name":"wan","up":true,"uptime":3300}"#).unwrap();
        let result = health(&board, &wan);
        assert_eq!(result.coverage(), (DAY - 1200, 1200));
        assert_eq!(result.hours[22].down, 900);
        assert_eq!(result.hours[23].down, 300);
        assert_eq!(result.reconnects, 1);
    }

    #[test]
    fn usage_expires_old_minutes_and_skips_pauses() {
        let mut usage = Usage::default();
        for n in 1..=28840 {
            let at = f64::from(n * 3);
            usage.record(
                at - 3.,
                Point {
                    at,
                    down: 6.,
                    up: 2.,
                },
            );
        }
        assert!(usage.0.len() <= 1441);
        let (bytes, covered) = usage.total().unwrap();
        assert!(covered && (86340.0..=86400.).contains(&bytes));
        usage.record(
            200000.,
            Point {
                at: 200003.,
                down: 8.,
                up: 0.,
            },
        );
        assert_eq!(usage.total(), Some((3., false)));
    }
}
