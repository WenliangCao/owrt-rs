//! Round trips measured by the router with one TCP handshake per target. A
//! refused connection is also one round trip, which is how a gateway without
//! any open port still answers. Targets are fixed: the browser cannot use this
//! to reach a host of its choice.

use super::Json;
use crate::bus::{object, string};
use std::io::ErrorKind;
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

const TARGETS: [(&str, &str); 6] = [
    ("baidu", "www.baidu.com"),
    ("bilibili", "www.bilibili.com"),
    ("wechat", "weixin.qq.com"),
    ("github", "github.com"),
    ("cloudflare", "one.one.one.one"),
    ("google", "www.google.com"),
];
const LIMIT: Duration = Duration::from_millis(1500);

fn answered(kind: ErrorKind) -> bool {
    kind == ErrorKind::ConnectionRefused
}

fn probe(host: &str, port: u16) -> Option<Duration> {
    let addresses: Vec<SocketAddr> = (host, port).to_socket_addrs().ok()?.collect();
    // The first attempt can include neighbour discovery; report the better one.
    let address = addresses
        .iter()
        .find(|a| a.is_ipv4())
        .or_else(|| addresses.first())?;
    let mut best = None;
    for _ in 0..2 {
        let start = Instant::now();
        let reply = TcpStream::connect_timeout(address, LIMIT);
        let elapsed = start.elapsed();
        match reply {
            Ok(_) => {}
            Err(error) if answered(error.kind()) => {}
            Err(_) => return best,
        }
        best = Some(best.map_or(elapsed, |b: Duration| b.min(elapsed)));
    }
    best
}

pub(super) fn measure(gateway: &str) -> Json {
    let mut targets = vec![("gateway", gateway, 80)];
    targets.extend(TARGETS.map(|(id, host)| (id, host, 443)));
    let results = std::thread::scope(|scope| {
        targets
            .into_iter()
            .filter(|(_, host, _)| !host.is_empty())
            .map(|(id, host, port)| (id, scope.spawn(move || probe(host, port))))
            .collect::<Vec<_>>()
            .into_iter()
            .map(|(id, task)| (id, task.join().ok().flatten()))
            .collect::<Vec<_>>()
    });
    Json::Array(
        results
            .into_iter()
            .map(|(id, time)| {
                object([
                    ("id", string(id)),
                    (
                        "us",
                        time.map_or(Json::Null, |t| Json::Int(t.as_micros() as i64)),
                    ),
                ])
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refused_connection_is_an_answer_and_a_name_error_is_not() {
        // Bind and drop: the port is then closed and refuses at once.
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .and_then(|l| l.local_addr())
            .unwrap()
            .port();
        assert!(probe("127.0.0.1", port).is_some());
        assert!(probe("name.invalid", 443).is_none());
    }
}
