//! The router keeps no history of its own: joins, leaves, link changes and
//! sign-ins are read back from the system log, streamed through logread so a
//! large ring never has to be held in memory. The log is the retention limit.

use super::Json;
use crate::bus::{object, string};
use crate::cgi::Status;
use std::collections::{BTreeMap, VecDeque};
use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};

const LIMIT: usize = 3000;
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

#[derive(Debug, PartialEq, Eq)]
enum Event<'a> {
    Station(&'a str, &'a str, bool),
    Interface(&'a str, bool),
    Link(&'a str, bool),
    Login(&'a str, &'a str, bool),
    Boot,
}

/// `Tue Dec 29 12:51:33 2026` as `2026-12-29 12:51:33`, in the router's zone.
fn stamp(line: &str) -> Option<(String, &str)> {
    let (time, rest) = line.split_at_checked(25)?;
    let mut part = time.split_ascii_whitespace().skip(1);
    let month = part.next()?;
    let month = MONTHS.iter().position(|m| *m == month)? + 1;
    let day: u8 = part.next()?.parse().ok()?;
    let clock = part.next().filter(|c| c.len() == 8)?;
    let year: u16 = part.next()?.parse().ok()?;
    // facility.level tag[pid]: text
    let (_, message) = rest.split_once(' ')?;
    Some((format!("{year}-{month:02}-{day:02} {clock}"), message))
}

fn quoted(text: &str) -> Option<(&str, &str)> {
    text.strip_prefix('\'')?.split_once('\'')
}

fn event(message: &str) -> Option<Event<'_>> {
    let (tag, text) = message.split_once(": ")?;
    let tag = tag.split('[').next().unwrap_or(tag);
    match tag {
        "hostapd" => {
            let (dev, text) = text.split_once(": ")?;
            let (kind, rest) = text.split_once(' ')?;
            let mac = rest.split(' ').next()?;
            match kind {
                "AP-STA-CONNECTED" => Some(Event::Station(mac, dev, true)),
                "AP-STA-DISCONNECTED" => Some(Event::Station(mac, dev, false)),
                _ => None,
            }
        }
        "netifd" => {
            if let Some(rest) = text.strip_prefix("Interface ") {
                let (name, state) = quoted(rest)?;
                return match state {
                    " is now up" => Some(Event::Interface(name, true)),
                    " is now down" => Some(Event::Interface(name, false)),
                    _ => None,
                };
            }
            let rest = text.strip_prefix("Network device ")?;
            let (name, state) = quoted(rest)?;
            match state {
                " link is up" => Some(Event::Link(name, true)),
                " link is down" => Some(Event::Link(name, false)),
                _ => None,
            }
        }
        "dropbear" => {
            let accepted = text.contains(" auth succeeded for ");
            if !accepted && !text.starts_with("Bad password attempt for ") {
                return None;
            }
            let (_, rest) = text.split_once(" for ")?;
            let (user, rest) = quoted(rest)?;
            let peer = rest.rsplit_once(" from ")?.1;
            Some(Event::Login(user, peer.rsplit_once(':')?.0, accepted))
        }
        "luci-rs" => {
            let (state, rest) = text.split_once(" login for ")?;
            let (user, peer) = rest.split_once(" from ")?;
            Some(Event::Login(user, peer, state == "accepted"))
        }
        "procd" if text == "- init complete -" => Some(Event::Boot),
        _ => None,
    }
}

/// The names dnsmasq handed out, for clients which are no longer leased.
fn lease(message: &str) -> Option<(&str, &str, &str)> {
    let (_, text) = message
        .strip_prefix("dnsmasq-dhcp")?
        .split_once("DHCPACK(")?;
    let mut part = text.split_once(") ")?.1.split(' ');
    let address = part.next()?;
    let mac = part.next().filter(|m| m.len() == 17)?;
    Some((mac, address, part.next().unwrap_or_default()))
}

fn row(at: &str, event: &Event<'_>) -> Json {
    let (kind, a, b, on) = match *event {
        Event::Station(mac, dev, on) => ("station", mac, dev, on),
        Event::Interface(name, on) => ("interface", name, "", on),
        Event::Link(name, on) => ("link", name, "", on),
        Event::Login(user, peer, on) => ("login", user, peer, on),
        Event::Boot => ("boot", "", "", true),
    };
    Json::Array(vec![
        string(at),
        string(kind),
        string(a.to_ascii_lowercase()),
        string(b),
        Json::Bool(on),
    ])
}

fn collect(lines: impl Iterator<Item = String>) -> Json {
    let mut events = VecDeque::new();
    let mut names: BTreeMap<String, (String, String)> = BTreeMap::new();
    let mut first = None;
    for line in lines {
        let Some((at, message)) = stamp(&line) else {
            continue;
        };
        if first.is_none() {
            first = Some(at.clone());
        }
        if let Some((mac, address, name)) = lease(message) {
            let known = names.entry(mac.to_ascii_lowercase()).or_default();
            known.0 = address.to_owned();
            if !name.is_empty() {
                known.1 = name.to_owned();
            }
        } else if let Some(event) = event(message) {
            if events.len() == LIMIT {
                events.pop_front();
            }
            events.push_back(row(&at, &event));
        }
    }
    object([
        ("since", first.map_or(Json::Null, string)),
        ("events", Json::Array(events.into())),
        (
            "names",
            Json::Object(
                names
                    .into_iter()
                    .map(|(mac, (address, name))| {
                        (mac, Json::Array(vec![string(address), string(name)]))
                    })
                    .collect(),
            ),
        ),
    ])
}

pub(super) fn read() -> Result<Json, Status> {
    let mut child = Command::new("/sbin/logread")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| Status::Unavailable)?;
    let output = child.stdout.take().ok_or(Status::Unavailable)?;
    let data = collect(
        BufReader::new(output)
            .split(b'\n')
            .map_while(Result::ok)
            .map(|line| String::from_utf8_lossy(&line).into_owned()),
    );
    let done = child.wait().is_ok_and(|status| status.success());
    done.then_some(data).ok_or(Status::Unavailable)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_lines_become_events_and_renewals_do_not() {
        let log = "\
Sat Dec 26 22:06:59 2026 daemon.notice netifd: wan (1504): udhcpc: sending renew to server 192.0.2.7
Sat Dec 26 22:11:31 2026 daemon.notice hostapd: phy0-ap0: AP-STA-CONNECTED 02:00:00:00:00:0A auth_alg=open
Sat Dec 26 22:11:32 2026 daemon.info dnsmasq-dhcp[1]: DHCPACK(br-lan) 192.0.2.5 02:00:00:00:00:0a iPhone
Sat Dec 26 22:11:33 2026 daemon.info dnsmasq-dhcp[1]: DHCPACK(br-lan) 192.0.2.6 02:00:00:00:00:0a
Sun Dec  6 02:00:01 2026 daemon.notice hostapd: phy0-ap0: AP-STA-DISCONNECTED 02:00:00:00:00:0a
Sun Dec  6 02:00:02 2026 daemon.notice netifd: Interface 'wan' is now down
Sun Dec  6 02:00:02 2026 daemon.notice netifd: Network device 'lan2' link is up
Sun Dec  6 02:00:03 2026 authpriv.notice dropbear[9]: Pubkey auth succeeded for 'root' with ssh-ed25519 key SHA256:x from 192.0.2.5:65164
Sun Dec  6 02:00:03 2026 authpriv.warn dropbear[9]: Bad password attempt for 'root' from 192.0.2.5:65165
Sun Dec  6 02:00:04 2026 authpriv.warn luci-rs: failed login for root from 192.0.2.9
garbage
Sun Dec  6 02:00:05 2026 user.info procd: - init complete -
";
        let data = collect(log.lines().map(str::to_owned));
        assert_eq!(
            data.to_compact(),
            concat!(
                r#"{"since":"2026-12-26 22:06:59","events":["#,
                r#"["2026-12-26 22:11:31","station","02:00:00:00:00:0a","phy0-ap0",true],"#,
                r#"["2026-12-06 02:00:01","station","02:00:00:00:00:0a","phy0-ap0",false],"#,
                r#"["2026-12-06 02:00:02","interface","wan","",false],"#,
                r#"["2026-12-06 02:00:02","link","lan2","",true],"#,
                r#"["2026-12-06 02:00:03","login","root","192.0.2.5",true],"#,
                r#"["2026-12-06 02:00:03","login","root","192.0.2.5",false],"#,
                r#"["2026-12-06 02:00:04","login","root","192.0.2.9",false],"#,
                r#"["2026-12-06 02:00:05","boot","","",true]],"#,
                r#""names":{"02:00:00:00:00:0a":["192.0.2.6","iPhone"]}}"#
            )
        );
    }

    #[test]
    fn a_noisy_log_keeps_the_newest_events() {
        let lines = (0..LIMIT + 5).map(|n| {
            format!("Sun Dec  6 02:00:02 2026 daemon.notice netifd: Interface 'i{n}' is now up")
        });
        let data = collect(lines);
        let events = data.get("events").unwrap().as_array().unwrap();
        assert_eq!(events.len(), LIMIT);
        assert_eq!(events[0].as_array().unwrap()[2], string("i5"));
    }
}
