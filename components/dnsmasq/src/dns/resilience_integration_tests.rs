use super::daemon::{ClientRequest, DaemonOptions, DnsDaemon, QueryResult};
use super::forward::Random;
use super::resilience::ResilienceConfig;
use super::upstream::Lifetime;
use super::wire::{Header, Message, Name, PacketWriter, Section};
use crate::config::dns::DnsConfig;
use crate::dns::forward::Question;
use crate::hosts::Hosts;
use std::io;
use std::net::{SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

struct Counter(u32);
impl Random for Counter {
    fn next_u32(&mut self) -> io::Result<u32> {
        self.0 = self.0.wrapping_add(1);
        Ok(self.0)
    }
}

fn query(name: &str, id: u16) -> Vec<u8> {
    let name = Name::from_ascii(name).unwrap();
    let mut writer = PacketWriter::new(id, 0x0100, 1232).unwrap();
    writer.question(&name, 1, 1).unwrap();
    writer.finish()
}

fn response(request: &[u8], ttl: u32, address: [u8; 4]) -> Vec<u8> {
    let header = Header::parse(request).unwrap();
    let question = Question::parse(request).unwrap();
    let mut writer = PacketWriter::new(header.id, 0x8180, 1232).unwrap();
    writer
        .question(&question.name, question.rrtype, question.class)
        .unwrap();
    writer
        .record(Section::Answer, &question.name, 1, 1, ttl, &address)
        .unwrap();
    writer.finish()
}

fn client(port: u16) -> ClientRequest {
    ClientRequest {
        source: SocketAddr::from(([127, 0, 0, 1], port)),
        destination: SocketAddr::from(([127, 0, 0, 1], 53)).ip(),
        interface: 0,
    }
}

fn options() -> DaemonOptions {
    DaemonOptions {
        upstream_lifetime: Lifetime::Fixed(Duration::from_millis(900)),
        ..DaemonOptions::default()
    }
}

fn unix_seconds() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

fn poll_n(
    daemon: &mut DnsDaemon<Counter>,
    count: usize,
    timeout: Duration,
) -> Vec<super::daemon::ClientResponse> {
    let deadline = Instant::now() + timeout;
    let mut all = Vec::new();
    while all.len() < count {
        let remaining = deadline.saturating_duration_since(Instant::now());
        assert!(
            !remaining.is_zero(),
            "timed out waiting for {count} upstream responses, got {}",
            all.len()
        );
        all.extend(
            daemon
                .poll(remaining.min(Duration::from_millis(50)))
                .unwrap(),
        );
    }
    all
}

fn poll_one(
    daemon: &mut DnsDaemon<Counter>,
    timeout: Duration,
) -> Vec<super::daemon::ClientResponse> {
    let deadline = Instant::now() + timeout;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        assert!(
            !remaining.is_zero(),
            "timed out waiting for upstream response"
        );
        let responses = daemon
            .poll(remaining.min(Duration::from_millis(50)))
            .unwrap();
        if !responses.is_empty() {
            return responses;
        }
    }
}

struct MockUdp {
    address: SocketAddr,
    stop: Arc<AtomicBool>,
    drop_enabled: Arc<AtomicBool>,
    answer_enabled: Arc<AtomicBool>,
    delay_ms: Arc<AtomicU64>,
    variable_delay: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<()>>,
}

impl MockUdp {
    fn start(drop_percent_pattern: bool, delay: Duration, answer: [u8; 4]) -> Self {
        Self::start_on("127.0.0.1:0", drop_percent_pattern, delay, answer).unwrap()
    }

    fn start_on(
        bind: &str,
        drop_percent_pattern: bool,
        delay: Duration,
        answer: [u8; 4],
    ) -> Option<Self> {
        let socket = UdpSocket::bind(bind).ok()?;
        socket
            .set_read_timeout(Some(Duration::from_millis(5)))
            .unwrap();
        let address = socket.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let drop_enabled = Arc::new(AtomicBool::new(true));
        let answer_enabled = Arc::new(AtomicBool::new(true));
        let delay_ms = Arc::new(AtomicU64::new(delay.as_millis() as u64));
        let variable_delay = Arc::new(AtomicBool::new(false));
        let worker_stop = Arc::clone(&stop);
        let worker_drop_enabled = Arc::clone(&drop_enabled);
        let worker_answer_enabled = Arc::clone(&answer_enabled);
        let worker_delay_ms = Arc::clone(&delay_ms);
        let worker_variable_delay = Arc::clone(&variable_delay);
        let thread = thread::spawn(move || {
            let mut input = [0; 2048];
            let mut count = 0usize;
            while !worker_stop.load(Ordering::Relaxed) {
                let Ok((length, peer)) = socket.recv_from(&mut input) else {
                    continue;
                };
                count = count.wrapping_add(1);
                // Deterministic 40% loss: the first two packets in every
                // five-packet round are silently dropped.
                if drop_percent_pattern
                    && worker_drop_enabled.load(Ordering::Relaxed)
                    && matches!(count % 5, 1 | 2)
                {
                    continue;
                }
                if !worker_answer_enabled.load(Ordering::Relaxed) {
                    continue;
                }
                let reply = response(&input[..length], 30, answer);
                let base_delay = worker_delay_ms.load(Ordering::Relaxed);
                let delay = if worker_variable_delay.load(Ordering::Relaxed) {
                    base_delay + u64::try_from(count.wrapping_mul(37) % 91).unwrap()
                } else {
                    base_delay
                };
                if let Ok(reply_socket) = socket.try_clone() {
                    thread::spawn(move || {
                        thread::sleep(Duration::from_millis(delay));
                        let _ = reply_socket.send_to(&reply, peer);
                    });
                }
            }
        });
        Some(Self {
            address,
            stop,
            drop_enabled,
            answer_enabled,
            delay_ms,
            variable_delay,
            thread: Some(thread),
        })
    }

    fn set_drop_enabled(&self, enabled: bool) {
        self.drop_enabled.store(enabled, Ordering::Relaxed);
    }

    fn set_answer_enabled(&self, enabled: bool) {
        self.answer_enabled.store(enabled, Ordering::Relaxed);
    }

    fn set_delay(&self, delay: Duration) {
        self.delay_ms
            .store(delay.as_millis() as u64, Ordering::Relaxed);
    }

    fn set_variable_delay(&self, enabled: bool) {
        self.variable_delay.store(enabled, Ordering::Relaxed);
    }
}

impl Drop for MockUdp {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[test]
fn udp_loss_hedging_answers_every_query_and_demotes_lossy_primary() {
    let lossy = MockUdp::start_on("[::1]:0", true, Duration::from_millis(25), [192, 0, 2, 101])
        .unwrap_or_else(|| MockUdp::start(true, Duration::from_millis(25), [192, 0, 2, 101]));
    let healthy = MockUdp::start(false, Duration::from_millis(80), [192, 0, 2, 102]);
    lossy.set_drop_enabled(false);
    let mut config = DnsConfig::default();
    config.no_resolv = false;
    let mut daemon = DnsDaemon::with_random(
        config,
        Hosts::new(),
        &[lossy.address, healthy.address],
        options(),
        Counter(0),
    )
    .unwrap();
    let mut resilience = ResilienceConfig::recommended();
    resilience.hedge_delay_ms = 35;
    daemon.set_resilience(resilience);

    // Seed the lossy server as the incumbent before enabling its loss pattern.
    // The first stock dnsmasq query is a broadcast race; with drops disabled it
    // wins that race at 25ms against the temporarily slow backup.
    let result = daemon
        .handle_udp(&query("loss-warmup.test", 0x2fff), client(52999))
        .unwrap();
    assert!(matches!(result, QueryResult::Forwarded(_)));
    assert_eq!(poll_one(&mut daemon, Duration::from_millis(900)).len(), 1);
    lossy.set_drop_enabled(true);
    healthy.set_delay(Duration::from_millis(5));

    let mut latencies = Vec::new();
    for index in 0..30u16 {
        let started = Instant::now();
        let result = daemon
            .handle_udp(
                &query(&format!("loss-{index}.test"), 0x3000 + index),
                client(53000 + index),
            )
            .unwrap();
        assert!(matches!(result, QueryResult::Forwarded(_)));
        let responses = poll_one(&mut daemon, Duration::from_millis(900));
        assert_eq!(responses.len(), 1, "query {index} was not answered");
        latencies.push(started.elapsed());
    }
    latencies.sort();
    assert!(latencies.last().copied().unwrap() < Duration::from_millis(500));
    assert!(latencies[latencies.len() * 95 / 100] < Duration::from_millis(100));
    let healthy_score = daemon.udp_health_snapshot(healthy.address).unwrap();
    assert!(healthy_score.success_rate_permille > 900);
    let lossy_health = daemon.udp_health_snapshot(lossy.address).unwrap();
    assert!(
        lossy_health.ewma_rtt_ms > healthy_score.ewma_rtt_ms
            || lossy_health.success_rate_permille < healthy_score.success_rate_permille
    );

    let mut disabled = ResilienceConfig::disabled();
    disabled.enabled = false;
    assert!(!disabled.enabled);
    assert_eq!(ResilienceConfig::default(), ResilienceConfig::disabled());
}

#[test]
fn tcp_health_is_isolated_from_udp_and_tcp_snapshot_prefers_healthy_server() {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    let blackhole = TcpListener::bind("127.0.0.1:0").unwrap();
    let blackhole_addr = blackhole.local_addr().unwrap();
    let healthy = TcpListener::bind("127.0.0.1:0").unwrap();
    let healthy_addr = healthy.local_addr().unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let worker_stop = Arc::clone(&stop);
    let tcp_worker = thread::spawn(move || {
        healthy.set_nonblocking(true).unwrap();
        while !worker_stop.load(Ordering::Relaxed) {
            let Ok((mut stream, _)) = healthy.accept() else {
                thread::sleep(Duration::from_millis(1));
                continue;
            };
            let mut prefix = [0; 2];
            if stream.read_exact(&mut prefix).is_err() {
                continue;
            }
            let length = usize::from(u16::from_be_bytes(prefix));
            let mut request = vec![0; length];
            if stream.read_exact(&mut request).is_err() {
                continue;
            }
            let reply = response(&request, 30, [192, 0, 2, 103]);
            let length = (reply.len() as u16).to_be_bytes();
            if stream
                .write_all(&length)
                .and_then(|()| stream.write_all(&reply))
                .is_ok()
            {
                worker_stop.store(true, Ordering::Relaxed);
            }
        }
    });
    // Keep the blackhole listener open but never accept or answer it. A wrong
    // server order therefore consumes the test deadline instead of failing fast
    // with connection-refused.

    let mut config = DnsConfig::default();
    config.no_resolv = false;
    let mut daemon = DnsDaemon::with_random(
        config,
        Hosts::new(),
        &[blackhole_addr, healthy_addr],
        options(),
        Counter(0),
    )
    .unwrap();
    daemon.set_resilience(ResilienceConfig::recommended());
    daemon.record_tcp_failure(blackhole_addr);
    daemon.record_tcp_failure(blackhole_addr);

    assert!(
        daemon
            .tcp_health_snapshot(blackhole_addr)
            .unwrap()
            .circuit_open
    );
    assert!(daemon.udp_health_snapshot(blackhole_addr).is_none());

    let mut service = daemon.tcp_snapshot().unwrap();
    let started = Instant::now();
    let reply = service
        .handle(
            &query("tcp-health.test", 0x4100),
            Instant::now() + Duration::from_millis(500),
            &|| false,
        )
        .unwrap();
    assert_eq!(Header::parse(&reply).unwrap().id, 0x4100);
    assert!(started.elapsed() < Duration::from_millis(50));
    drop(blackhole);
    stop.store(true, Ordering::Relaxed);
    let _ = tcp_worker.join();
}

#[test]
fn tcp_fallback_success_rtt_excludes_failed_primary_time() {
    use std::net::TcpListener;

    let blackhole = TcpListener::bind("127.0.0.1:0").unwrap();
    let blackhole_addr = blackhole.local_addr().unwrap();
    let blackhole_worker = thread::spawn(move || {
        let (stream, _) = blackhole.accept().unwrap();
        thread::sleep(Duration::from_millis(200));
        drop(stream);
    });
    let healthy = TcpListener::bind("127.0.0.1:0").unwrap();
    let healthy_addr = healthy.local_addr().unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let answerer = spawn_tcp_answerer(healthy, Arc::clone(&stop));

    let mut config = DnsConfig::default();
    config.no_resolv = false;
    let mut daemon = DnsDaemon::with_random(
        config,
        Hosts::new(),
        &[blackhole_addr, healthy_addr],
        options(),
        Counter(0),
    )
    .unwrap();
    daemon.set_resilience(ResilienceConfig::recommended());

    let mut service = daemon.tcp_snapshot().unwrap();
    let reply = service
        .handle(
            &query("tcp-fallback-rtt.test", 0x4200),
            Instant::now() + Duration::from_secs(2),
            &|| false,
        )
        .unwrap();
    assert_eq!(Header::parse(&reply).unwrap().id, 0x4200);
    let (server, rtt_ms) = service.take_completed_reply_server().unwrap();
    assert_eq!(server, healthy_addr);
    assert!(
        rtt_ms < 100,
        "fallback RTT included the failed primary wait: {rtt_ms}ms"
    );

    blackhole_worker.join().unwrap();
    stop.store(true, Ordering::Relaxed);
    let _ = answerer.join();
}

#[test]
fn fresh_cache_hit_near_expiry_latches_prefetch_and_refresh_reaches_upstream() {
    let upstream = MockUdp::start(false, Duration::from_millis(1), [192, 0, 2, 104]);
    let mut config = DnsConfig::default();
    config.no_resolv = false;
    let mut daemon = DnsDaemon::with_random(
        config,
        Hosts::new(),
        &[upstream.address],
        options(),
        Counter(0),
    )
    .unwrap();
    daemon.set_resilience(ResilienceConfig::recommended());
    daemon.enable_cache(8, 0, 0, super::cache::StalePolicy::Disabled);

    let request = query("prefetch.test", 0x4200);
    let mut upstream_request = request.clone();
    upstream_request[..2].copy_from_slice(&0x1234u16.to_be_bytes());
    let reply = response(&upstream_request, 3, [192, 0, 2, 104]);
    // Insert as if the reply arrived two seconds ago: the three-second
    // original TTL leaves one second, inside the clamped 10% prefetch window.
    daemon.cache_tcp_reply(&reply, unix_seconds() - 2);

    let result = daemon.forward_udp(&request, client(54200)).unwrap();
    assert!(matches!(result, QueryResult::Cached(_)));
    assert!(daemon.take_prefetch_needed());
    assert!(!daemon.take_prefetch_needed());

    let refresh = daemon
        .refresh_udp_on_listener(&request, client(54200), None)
        .unwrap();
    assert!(matches!(refresh, QueryResult::Forwarded(_)));
    let responses = daemon.poll(Duration::from_millis(500)).unwrap();
    assert!(
        responses.is_empty(),
        "background refresh has no client recipient"
    );

    let refreshed = daemon.forward_udp(&request, client(54201)).unwrap();
    let QueryResult::Cached(packet) = refreshed else {
        panic!("refresh did not update the cache");
    };
    let message = Message::parse(&packet).unwrap();
    let answer = message.records(Section::Answer).next().unwrap();
    assert_eq!(answer.rdata, &[192, 0, 2, 104]);
    assert!(
        answer.ttl > 5,
        "refresh should replace the one-second residual TTL, got {}",
        answer.ttl
    );
}

#[derive(Debug)]
struct AbStats {
    latencies: Vec<Duration>,
    retries: u32,
    timeouts: u32,
}

impl AbStats {
    fn percentile(&self, pct: usize) -> Duration {
        let mut sorted = self.latencies.clone();
        sorted.sort();
        sorted[(sorted.len() * pct / 100).min(sorted.len() - 1)]
    }

    fn line(&self, label: &str) -> String {
        format!(
            "{label}: p50={:?} p95={:?} max={:?} retries={} timeouts={}",
            self.percentile(50),
            self.percentile(95),
            self.latencies.iter().max().copied().unwrap_or_default(),
            self.retries,
            self.timeouts
        )
    }
}

fn poll_response_within(daemon: &mut DnsDaemon<Counter>, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return false;
        }
        if !daemon
            .poll(remaining.min(Duration::from_millis(20)))
            .unwrap()
            .is_empty()
        {
            return true;
        }
    }
}

fn udp_ab_side(enabled: bool) -> AbStats {
    let lossy = MockUdp::start(true, Duration::from_millis(25), [192, 0, 2, 111]);
    lossy.set_drop_enabled(false);
    let mut config = DnsConfig::default();
    config.no_resolv = false;
    let healthy = MockUdp::start(false, Duration::from_millis(5), [192, 0, 2, 112]);
    healthy.set_answer_enabled(false);
    let mut daemon = DnsDaemon::with_random(
        config,
        Hosts::new(),
        &[lossy.address, healthy.address],
        options(),
        Counter(0),
    )
    .unwrap();
    // Prime stock dnsmasq's last-server preference while the secondary discards replies.
    let prime = query("udp-ab-prime.test", 0x5000);
    assert!(matches!(
        daemon.handle_udp(&prime, client(55000)).unwrap(),
        QueryResult::Forwarded(_)
    ));
    assert!(poll_response_within(
        &mut daemon,
        Duration::from_millis(500)
    ));

    healthy.set_answer_enabled(true);
    lossy.set_drop_enabled(true);
    if enabled {
        let mut resilience = ResilienceConfig::recommended();
        resilience.hedge_delay_ms = 35;
        daemon.set_resilience(resilience);
    }

    let mut stats = AbStats {
        latencies: Vec::new(),
        retries: 0,
        timeouts: 0,
    };
    for index in 0..50u16 {
        let request = query(&format!("udp-ab-{index}.test"), 0x5100 + index);
        let started = Instant::now();
        let mut answered = false;
        for attempt in 0..3u16 {
            if attempt != 0 {
                stats.retries += 1;
            }
            assert!(matches!(
                daemon.handle_udp(&request, client(55100 + index)).unwrap(),
                QueryResult::Forwarded(_)
            ));
            if poll_response_within(&mut daemon, Duration::from_millis(1000)) {
                answered = true;
                break;
            }
        }
        if !answered {
            stats.timeouts += 1;
        }
        stats.latencies.push(started.elapsed());
    }
    stats
}

#[test]
#[ignore = "measurement benchmark; run explicitly with --nocapture"]
fn ab_udp_loss_measurement() {
    let stock = udp_ab_side(false);
    let resilient = udp_ab_side(true);
    println!("AB1 {}", stock.line("stock-disabled"));
    println!("AB1 {}", resilient.line("resilience-enabled"));
}

fn spawn_tcp_answerer(
    listener: std::net::TcpListener,
    stop: Arc<AtomicBool>,
) -> thread::JoinHandle<()> {
    use std::io::{Read, Write};
    listener.set_nonblocking(true).unwrap();
    thread::spawn(move || {
        while !stop.load(Ordering::Relaxed) {
            let Ok((mut stream, _)) = listener.accept() else {
                thread::sleep(Duration::from_millis(1));
                continue;
            };
            let mut prefix = [0; 2];
            if stream.read_exact(&mut prefix).is_err() {
                continue;
            }
            let length = usize::from(u16::from_be_bytes(prefix));
            let mut request = vec![0; length];
            if stream.read_exact(&mut request).is_err() {
                continue;
            }
            let reply = response(&request, 30, [192, 0, 2, 113]);
            let length = (reply.len() as u16).to_be_bytes();
            let _ = stream
                .write_all(&length)
                .and_then(|()| stream.write_all(&reply));
        }
    })
}

fn tcp_ab_side(enabled: bool) -> (Vec<Duration>, u32) {
    // TEST-NET-1 has no responder on the oracle measurement host, so TCP
    // connect remains in flight until the implementation's connect timeout.
    // This measures connect blackholing rather than connection refusal.
    let blackhole_addr = SocketAddr::from(([192, 0, 2, 1], 53));
    // Keep the healthy secondary in the same address family so the blackhole
    // remains the initial primary; otherwise the intentional IPv6 bonus would
    // bypass the degraded-primary case being measured.
    let healthy = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let healthy_addr = healthy.local_addr().unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let answerer = spawn_tcp_answerer(healthy, Arc::clone(&stop));

    let mut config = DnsConfig::default();
    config.no_resolv = false;
    let mut daemon = DnsDaemon::with_random(
        config,
        Hosts::new(),
        &[blackhole_addr, healthy_addr],
        options(),
        Counter(0),
    )
    .unwrap();
    if enabled {
        daemon.set_resilience(ResilienceConfig::recommended());
    }
    let mut latencies = Vec::new();
    let mut timeouts = 0;
    for index in 0..10u16 {
        let started = Instant::now();
        let mut service = daemon.tcp_snapshot().unwrap();
        let result = service.handle(
            &query(&format!("tcp-ab-{index}.test"), 0x6000 + index),
            Instant::now() + Duration::from_millis(5000),
            &|| false,
        );
        for failure in service.take_connection_failures() {
            if enabled {
                daemon.record_tcp_failure(failure);
            }
        }
        if enabled {
            if let Some((server, rtt)) = service.take_completed_reply_server() {
                daemon.record_tcp_success(server, rtt);
            }
        }
        if result.is_err() {
            timeouts += 1;
        }
        latencies.push(started.elapsed());
    }
    stop.store(true, Ordering::Relaxed);
    let _ = answerer.join();
    (latencies, timeouts)
}

fn tcp_lines(label: &str, latencies: &[Duration], timeouts: u32) -> String {
    let stats = AbStats {
        latencies: latencies[1..].to_vec(),
        retries: 0,
        timeouts,
    };
    format!(
        "{label}: q1={:?} q2-10-p50={:?} q2-10-p95={:?} q2-10-max={:?} timeouts={timeouts}",
        latencies[0],
        stats.percentile(50),
        stats.percentile(95),
        latencies[1..].iter().max().copied().unwrap_or_default()
    )
}

#[test]
#[ignore = "measurement benchmark; run explicitly with --nocapture"]
fn ab_tcp_blackhole_measurement() {
    let (stock, stock_timeouts) = tcp_ab_side(false);
    let (resilient, resilient_timeouts) = tcp_ab_side(true);
    println!(
        "AB2 {}",
        tcp_lines("stock-disabled", &stock, stock_timeouts)
    );
    println!(
        "AB2 {}",
        tcp_lines("resilience-enabled", &resilient, resilient_timeouts)
    );
}

#[test]
fn disabled_resilience_never_writes_udp_or_tcp_health() {
    let server = MockUdp::start(false, Duration::from_millis(2), [192, 0, 2, 150]);
    let mut config = DnsConfig::default();
    config.no_resolv = false;
    let mut daemon = DnsDaemon::with_random(
        config,
        Hosts::new(),
        &[server.address],
        options(),
        Counter(0),
    )
    .unwrap();
    daemon.set_resilience(ResilienceConfig::disabled());

    let result = daemon
        .handle_udp(&query("disabled-hit.test", 0x6100), client(56100))
        .unwrap();
    assert!(matches!(result, QueryResult::Forwarded(_)));
    assert_eq!(poll_one(&mut daemon, Duration::from_millis(500)).len(), 1);
    assert!(daemon.udp_health_snapshot(server.address).is_none());

    server.set_answer_enabled(false);
    let result = daemon
        .handle_udp(&query("disabled-timeout.test", 0x6101), client(56101))
        .unwrap();
    assert!(matches!(result, QueryResult::Forwarded(_)));
    let deadline = Instant::now() + Duration::from_millis(1100);
    while daemon
        .poll(deadline.saturating_duration_since(Instant::now()))
        .unwrap()
        .is_empty()
        && Instant::now() < deadline
    {}
    assert!(daemon.udp_health_snapshot(server.address).is_none());

    let tcp_listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let tcp_addr = tcp_listener.local_addr().unwrap();
    let tcp_stop = Arc::new(AtomicBool::new(false));
    let tcp_worker = spawn_tcp_answerer(tcp_listener, Arc::clone(&tcp_stop));
    let mut tcp_config = DnsConfig::default();
    tcp_config.no_resolv = false;
    let mut tcp_daemon =
        DnsDaemon::with_random(tcp_config, Hosts::new(), &[tcp_addr], options(), Counter(0))
            .unwrap();
    tcp_daemon.set_resilience(ResilienceConfig::disabled());
    let mut tcp = tcp_daemon.tcp_snapshot().unwrap();
    let reply = tcp
        .handle(
            &query("disabled-tcp-success.test", 0x6102),
            Instant::now() + Duration::from_millis(500),
            &|| false,
        )
        .unwrap();
    assert_eq!(Header::parse(&reply).unwrap().id, 0x6102);
    let (address, rtt_ms) = tcp.take_completed_reply_server().unwrap();
    tcp_daemon.record_tcp_success(address, rtt_ms);
    assert!(tcp_daemon.tcp_health_snapshot(tcp_addr).is_none());
    tcp_stop.store(true, Ordering::Relaxed);
    let _ = tcp_worker.join();

    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let closed_addr = closed.local_addr().unwrap();
    drop(closed);
    let mut closed_config = DnsConfig::default();
    closed_config.no_resolv = false;
    let mut closed_daemon = DnsDaemon::with_random(
        closed_config,
        Hosts::new(),
        &[closed_addr],
        options(),
        Counter(0),
    )
    .unwrap();
    closed_daemon.set_resilience(ResilienceConfig::disabled());
    let mut closed_tcp = closed_daemon.tcp_snapshot().unwrap();
    let _ = closed_tcp.handle(
        &query("disabled-tcp-failure.test", 0x6103),
        Instant::now() + Duration::from_millis(500),
        &|| false,
    );
    let failures = closed_tcp.take_connection_failures();
    assert!(!failures.is_empty());
    for address in failures {
        closed_daemon.record_tcp_failure(address);
    }
    assert!(closed_daemon.tcp_health_snapshot(closed_addr).is_none());
    assert!(daemon.udp_health_snapshot(server.address).is_none());
    assert!(daemon.tcp_health_snapshot(server.address).is_none());
}

#[test]
fn two_healthy_variable_rtt_servers_never_trip_circuit_breaker() {
    let first = MockUdp::start(false, Duration::from_millis(30), [192, 0, 2, 160]);
    let second = MockUdp::start(false, Duration::from_millis(30), [192, 0, 2, 161]);
    first.set_variable_delay(true);
    second.set_variable_delay(true);
    let mut config = DnsConfig::default();
    config.no_resolv = false;
    let mut daemon = DnsDaemon::with_random(
        config,
        Hosts::new(),
        &[first.address, second.address],
        options(),
        Counter(0),
    )
    .unwrap();
    let mut resilience = ResilienceConfig::recommended();
    resilience.hedge_delay_ms = 50;
    resilience.circuit_open_failures = 2;
    daemon.set_resilience(resilience);

    for batch in 0..30u16 {
        for index in 0..10u16 {
            let query_index = batch * 10 + index;
            let result = daemon
                .handle_udp(
                    &query(&format!("stress-{query_index}.test"), 0x6200 + query_index),
                    client(56200 + query_index),
                )
                .unwrap();
            assert!(matches!(result, QueryResult::Forwarded(_)));
        }
        let responses = poll_n(&mut daemon, 10, Duration::from_millis(1500));
        assert_eq!(responses.len(), 10, "batch {batch} was not fully answered");
    }

    for server in [&first, &second] {
        let health = daemon.udp_health_snapshot(server.address).unwrap();
        assert!(!health.circuit_open);
        assert_eq!(health.consecutive_failures, 0);
    }
}

#[test]
fn periodic_probe_rediscovers_faster_backup() {
    let first = MockUdp::start(false, Duration::from_millis(25), [192, 0, 2, 170]);
    let second = MockUdp::start(false, Duration::from_millis(80), [192, 0, 2, 171]);
    let mut config = DnsConfig::default();
    config.no_resolv = false;
    let mut daemon = DnsDaemon::with_random(
        config,
        Hosts::new(),
        &[first.address, second.address],
        options(),
        Counter(0),
    )
    .unwrap();
    let mut resilience = ResilienceConfig::recommended();
    resilience.hedge_delay_ms = 0;
    daemon.set_resilience(resilience);

    // Establish the initial ordering while the backup is slower.
    for index in 0..3u16 {
        let result = daemon
            .handle_udp(
                &query(&format!("probe-warm-{index}.test"), 0x6300 + index),
                client(56300 + index),
            )
            .unwrap();
        assert!(matches!(result, QueryResult::Forwarded(_)));
        assert_eq!(poll_one(&mut daemon, Duration::from_millis(500)).len(), 1);
    }
    second.set_delay(Duration::from_millis(3));

    for index in 0..55u16 {
        let result = daemon
            .handle_udp(
                &query(&format!("probe-{index}.test"), 0x6310 + index),
                client(56310 + index),
            )
            .unwrap();
        assert!(matches!(result, QueryResult::Forwarded(_)));
        assert_eq!(poll_one(&mut daemon, Duration::from_millis(500)).len(), 1);
    }

    let first_health = daemon.udp_health_snapshot(first.address).unwrap();
    let second_health = daemon.udp_health_snapshot(second.address).unwrap();
    assert!(
        second_health.ewma_rtt_ms < first_health.ewma_rtt_ms,
        "backup EWMA {:?} did not drop below primary {:?}",
        second_health.ewma_rtt_ms,
        first_health.ewma_rtt_ms
    );

    let result = daemon
        .handle_udp(&query("probe-after.test", 0x6400), client(56400))
        .unwrap();
    assert!(matches!(result, QueryResult::Forwarded(_)));
    let responses = poll_one(&mut daemon, Duration::from_millis(500));
    assert_eq!(responses.len(), 1);
    assert!(
        responses[0].packet.ends_with(&[192, 0, 2, 171]),
        "post-rediscovery query was not answered by the faster backup"
    );
}
