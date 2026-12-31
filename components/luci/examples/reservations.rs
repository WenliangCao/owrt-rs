//! Exercise the installed CGI contract and real rpcd session deltas in the
//! disposable ARM lab described in docs/reviews/luci-status. No command,
//! URL, credential or destination can be supplied on the command line.
//! This program only stages synthetic leases and reverts them, never commits.

#![forbid(unsafe_code)]

mod lab;
use lab::{Client, Reply, check};
use std::fs;
use std::io::{self, Error};

const OVERVIEW: &str = "/admin/status/overview";
const V4: &str = "reservation=4:02:00:00:00:00:AA:192.0.2.30";
const V6: &str = "reservation=6:00010001233412340200000000dd%25:2001:db8::20";

impl Client {
    fn login() -> io::Result<Self> {
        let mut client = Self::authenticate("root")?;
        let home = client.request(OVERVIEW, "", "")?;
        check(
            home.status == 200
                && home.body.contains("data-deck=\"home\"")
                && home.body.contains("4:02:00:00:00:00:AA:192.0.2.30"),
            "expected a reservable IPv4 lease in the console snapshot",
        )?;
        client.accept_token(&home)?;
        Ok(client)
    }

    fn post(&self, claim: &str) -> io::Result<Reply> {
        self.request(OVERVIEW, "", &format!("{claim}&token={}", self.token))
    }

    fn changes(&self) -> io::Result<usize> {
        let reply=self.request("/admin/ubus","",r#"{"jsonrpc":"2.0","id":7,"method":"call","params":["00000000000000000000000000000000","uci","changes",{}]}"#)?;
        let doc = owrt_ubus::json::parse_unique(reply.body.as_bytes())
            .map_err(|_| Error::other("changes reply"))?;
        let list = doc
            .get("result")
            .and_then(|j| j.as_array())
            .and_then(|a| a.get(1))
            .and_then(|r| r.get("changes"))
            .ok_or_else(|| Error::other("changes unavailable"))?;
        match list {
            owrt_ubus::json::Json::Object(entries) if entries.is_empty() => Ok(0),
            owrt_ubus::json::Json::Object(entries)
                if entries.len() == 1 && entries[0].0 == "dhcp" =>
            {
                entries[0]
                    .1
                    .as_array()
                    .map(<[_]>::len)
                    .ok_or_else(|| Error::other("expected journal"))
            }
            _ => Err(Error::other("unexpected journal")),
        }
    }
}

fn main() -> io::Result<()> {
    lab::require()?;
    let unchanged = fs::read("/etc/config/dhcp")?;
    let c = Client::login()?;
    check(c.changes()? == 0, "dirty session")?;
    for (request, expected) in [
        (c.request(OVERVIEW, "", &format!("{V4}&token=bad"))?, 403),
        (c.request(OVERVIEW, &format!("token={}", c.token), V4)?, 403),
        (c.post(&format!("{V4}&token={}", c.token))?, 403),
        (c.post("reservation=4:02:00:00:00:00:BB:192.0.2.31")?, 400),
        (c.post("reservation=4:02:00:00:00:00:CC:192.0.2.30")?, 404),
    ] {
        check(request.status == expected, "negative control failed")?;
    }
    check(c.changes()? == 0, "unauthorized edit")?;
    let attempt = || c.post(&format!("{V4}&name=discard&ip=192.0.2.77"));
    let (first, second) = std::thread::scope(|scope| {
        let other = scope.spawn(attempt);
        let own = attempt();
        (
            own,
            other
                .join()
                .unwrap_or_else(|_| Err(Error::other("concurrent submit failed"))),
        )
    });
    let mut pair = [first?, second?];
    pair.sort_by_key(|r| r.status);
    check(
        pair[0].status == 200 && matches!(pair[1].status, 400 | 503),
        "duplicate submit was not rejected",
    )?;
    check(
        pair[0].body.contains("192.0.2.30")
            && !pair[0].body.contains("192.0.2.77")
            && pair[0].body.contains("02:00:00:00:00:aa"),
        "wrong server-side lease",
    )?;
    check(
        c.changes()? == 4 && c.post(V4)?.status == 400,
        "unexpected IPv4 delta",
    )?;
    let v6 = c.post(V6)?;
    check(
        v6.status == 200
            && v6.body.contains("00010001233412340200000000dd")
            && v6.body.contains("hostid=<strong>'20'</strong>"),
        "wrong IPv6 delta",
    )?;
    check(
        c.post(V6)?.status == 400 && c.changes()? == 9,
        "duplicate IPv6 delta",
    )?;
    check(Client::login()?.changes()? == 0, "session isolation")?;
    check(
        fs::read("/etc/config/dhcp")? == unchanged,
        "unexpected commit",
    )?;
    check(
        c.request("/admin/uci/revert", "", &format!("token={}", c.token))?
            .status
            == 200
            && c.changes()? == 0
            && fs::read("/etc/config/dhcp")? == unchanged,
        "revert did not restore baseline",
    )?;
    println!(
        "reservations: five negative controls, concurrent IPv4 POST ({}, {}), IPv6, journal 0/4/9/0, second session 0, disk unchanged",
        pair[0].status, pair[1].status
    );
    Ok(())
}
