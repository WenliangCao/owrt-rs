use rustix::event::{poll, PollFd, PollFlags, Timespec};
use rustix::fd::OwnedFd;
use rustix::io::Errno;
use rustix::net::{self, AddressFamily, SocketFlags, SocketType};
use std::net::SocketAddrV4;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TargetOutcome {
    pub target: SocketAddrV4,
    pub reachable: bool,
    pub rtt_ms: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeReport {
    pub outcomes: Vec<TargetOutcome>,
}

impl ProbeReport {
    pub fn reachable_count(&self) -> usize {
        self.outcomes
            .iter()
            .filter(|outcome| outcome.reachable)
            .count()
    }

    pub fn total(&self) -> usize {
        self.outcomes.len()
    }
}

pub trait Prober {
    fn probe(&self, targets: &[SocketAddrV4], timeout: Duration) -> ProbeReport;
}

#[derive(Debug, Default, Clone, Copy)]
pub struct NonblockingTcpProber;

struct PendingSocket {
    index: usize,
    target: SocketAddrV4,
    fd: OwnedFd,
    started: Instant,
    outcome: Option<TargetOutcome>,
}

impl NonblockingTcpProber {
    pub fn new() -> Self {
        Self
    }

    fn finish(fd: &OwnedFd, target: SocketAddrV4, started: Instant) -> TargetOutcome {
        let reachable = matches!(net::sockopt::socket_error(fd), Ok(Ok(())));
        TargetOutcome {
            target,
            reachable,
            rtt_ms: started.elapsed().as_millis().min(u128::from(u32::MAX)) as u32,
        }
    }
}

impl Prober for NonblockingTcpProber {
    fn probe(&self, targets: &[SocketAddrV4], timeout: Duration) -> ProbeReport {
        let begin = Instant::now();
        let deadline = begin.checked_add(timeout).unwrap_or(begin);
        let mut outcomes = Vec::new();
        let mut pending = Vec::new();
        for (index, &target) in targets.iter().enumerate() {
            let started = Instant::now();
            let socket = net::socket_with(
                AddressFamily::INET,
                SocketType::STREAM,
                SocketFlags::NONBLOCK | SocketFlags::CLOEXEC,
                Some(net::ipproto::TCP),
            );
            let Ok(fd) = socket else {
                outcomes.push((
                    index,
                    TargetOutcome {
                        target,
                        reachable: false,
                        rtt_ms: 0,
                    },
                ));
                continue;
            };
            match net::connect(&fd, &target) {
                Ok(()) => outcomes.push((
                    index,
                    TargetOutcome {
                        target,
                        reachable: true,
                        rtt_ms: started.elapsed().as_millis().min(u128::from(u32::MAX)) as u32,
                    },
                )),
                Err(error) if error == Errno::INPROGRESS || error == Errno::WOULDBLOCK => {
                    pending.push(PendingSocket {
                        index,
                        target,
                        fd,
                        started,
                        outcome: None,
                    });
                }
                Err(_) => outcomes.push((
                    index,
                    TargetOutcome {
                        target,
                        reachable: false,
                        rtt_ms: started.elapsed().as_millis().min(u128::from(u32::MAX)) as u32,
                    },
                )),
            }
        }

        while pending.iter().any(|entry| entry.outcome.is_none()) {
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            let mut fds = Vec::new();
            let mut positions = Vec::new();
            for (index, entry) in pending.iter().enumerate() {
                if entry.outcome.is_none() {
                    fds.push(PollFd::new(&entry.fd, PollFlags::OUT));
                    positions.push(index);
                }
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            let Ok(timespec) = Timespec::try_from(remaining) else {
                break;
            };
            match poll(&mut fds, Some(&timespec)) {
                Ok(_) => {
                    let ready = fds
                        .iter()
                        .zip(positions)
                        .filter_map(|(pollfd, position)| {
                            (!pollfd.revents().is_empty()).then_some(position)
                        })
                        .collect::<Vec<_>>();
                    drop(fds);
                    for position in ready {
                        let entry = &mut pending[position];
                        if entry.outcome.is_none() {
                            entry.outcome =
                                Some(Self::finish(&entry.fd, entry.target, entry.started));
                        }
                    }
                }
                Err(error) if error == Errno::INTR => continue,
                Err(_) => break,
            }
        }
        for entry in pending {
            outcomes.push((
                entry.index,
                entry.outcome.unwrap_or(TargetOutcome {
                    target: entry.target,
                    reachable: false,
                    rtt_ms: timeout.as_millis().min(u128::from(u32::MAX)) as u32,
                }),
            ));
        }
        outcomes.sort_by_key(|(index, _)| *index);
        ProbeReport {
            outcomes: outcomes.into_iter().map(|(_, outcome)| outcome).collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, TcpListener};

    #[test]
    fn concurrent_loopback_and_refused_targets_finish_together() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let open = match listener.local_addr().unwrap() {
            std::net::SocketAddr::V4(addr) => addr,
            std::net::SocketAddr::V6(_) => unreachable!(),
        };
        let closed = SocketAddrV4::new(Ipv4Addr::LOCALHOST, 9);
        let targets = [open, closed];
        let start = Instant::now();
        let report = NonblockingTcpProber.probe(&targets, Duration::from_millis(300));
        assert_eq!(report.total(), 2);
        assert_eq!(report.reachable_count(), 1);
        assert!(
            report
                .outcomes
                .iter()
                .find(|x| x.target == open)
                .unwrap()
                .reachable
        );
        assert!(
            !report
                .outcomes
                .iter()
                .find(|x| x.target == closed)
                .unwrap()
                .reachable
        );
        assert!(start.elapsed() < Duration::from_millis(300));
    }

    #[test]
    fn timeout_is_shared_across_all_pending_sockets() {
        let target = SocketAddrV4::new(Ipv4Addr::new(192, 0, 2, 1), 80);
        let start = Instant::now();
        let report = NonblockingTcpProber.probe(&[target, target], Duration::from_millis(80));
        assert_eq!(report.total(), 2);
        assert!(start.elapsed() < Duration::from_millis(160));
    }
    #[test]
    fn outcome_order_matches_input_not_socket_address() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let open = match listener.local_addr().unwrap() {
            std::net::SocketAddr::V4(addr) => addr,
            std::net::SocketAddr::V6(_) => unreachable!(),
        };
        let closed = SocketAddrV4::new(Ipv4Addr::LOCALHOST, 9);
        let targets = [open, closed];
        let report = NonblockingTcpProber.probe(&targets, Duration::from_millis(100));
        assert_eq!(
            report
                .outcomes
                .iter()
                .map(|outcome| outcome.target)
                .collect::<Vec<_>>(),
            targets
        );
    }
}
