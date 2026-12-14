//! A feed is a one-way mix. Nothing here can advance CRNG readiness by
//! assertion. Linux 6.12's random_poll transitions once (OUT -> IN).
use super::{Health, Secret, device, kmsg, send};
use rustix::event::{PollFd, PollFlags, Timespec, pause, poll};
use rustix::io::{Errno, Result};
use std::io::{self, Write};
use std::os::fd::OwnedFd;

type Collect = fn(&mut [u8; 64]) -> std::result::Result<(), Health>;

#[derive(Debug, Eq, PartialEq)]
enum Readiness {
    Cold,
    Ready,
}
#[derive(Debug, Eq, PartialEq)]
enum Failure {
    Source(Health),
    Mix(Errno),
    Wait(Errno),
}

// The upstream estimate is a sizing input, never a request to the
// kernel. A complete feed uses twice this many conditioned bytes.
struct UpstreamClaim(u16);
impl UpstreamClaim {
    const fn bytes_at_double_sampling(self) -> usize {
        self.0 as usize / 8 * 2
    }
}
const FEED: usize = UpstreamClaim(256).bytes_at_double_sampling();

enum Jitter {}
// No numeric credit field or raw-sample constructor. The only possible
// disposition of an unassessed block is uncredited mixing or destruction.
struct Conditioned<'a>(&'a [u8; FEED]);
impl<'a> Conditioned<'a> {
    fn gather(
        storage: &'a mut Secret<Jitter, FEED>,
        collect: Collect,
    ) -> std::result::Result<Self, Failure> {
        collect(&mut storage.bytes).map_err(Failure::Source)?;
        Ok(Self(&storage.bytes))
    }
}

fn feed_until_ready(
    gather: Collect,
    mut mix: impl FnMut(Conditioned<'_>) -> Result<()>,
    mut wait: impl FnMut() -> Result<Readiness>,
) -> std::result::Result<(), Failure> {
    loop {
        {
            // In particular, attempt the first feed even on a warm boot.
            let mut storage = Secret::empty();
            let block = Conditioned::gather(&mut storage, gather)?;
            mix(block).map_err(Failure::Mix)?;
        }
        if wait().map_err(Failure::Wait)? == Readiness::Ready {
            return Ok(());
        }
    }
}

fn ready(fd: &OwnedFd) -> Result<Readiness> {
    // POLLOUT stays asserted before initialization. With zero credit it
    // would cause a tight refill loop. Wait on the opposite edge with a
    // one-second cold retry interval; no recurring timeout once ready.
    let mut fds = [PollFd::new(fd, PollFlags::IN)];
    let interval = Timespec {
        tv_sec: 1,
        tv_nsec: 0,
    };
    loop {
        match poll(&mut fds, Some(&interval)) {
            Err(Errno::INTR) => continue,
            Err(e) => return Err(e),
            Ok(0) => return Ok(Readiness::Cold),
            Ok(_) if fds[0].revents() == PollFlags::IN => return Ok(Readiness::Ready),
            Ok(_) => return Err(Errno::IO),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Log {
    Kmsg,
    Stderr,
}
impl Log {
    fn line(self, level: u8, message: std::fmt::Arguments<'_>) {
        match self {
            Self::Kmsg => kmsg(format_args!("<{level}>urngd: {message}\n")),
            Self::Stderr => {
                let _ = writeln!(io::stderr(), "urngd: {message}");
            }
        }
    }
}

// musl getopt stops at the first operand. A release build accepts -S,
// not the optional debugging interface.
fn options<'a>(mut args: impl Iterator<Item = &'a [u8]>) -> std::result::Result<Log, Option<u8>> {
    let mut log = Log::Kmsg;
    while let Some(arg) = args.next() {
        if !arg.starts_with(b"-") || matches!(arg, b"-" | b"--") {
            break;
        }
        for (i, &c) in arg[1..].iter().enumerate() {
            match c {
                b'S' => log = Log::Stderr,
                b'd' if arg.len() > i + 2 || args.next().is_some() => return Err(None),
                _ => return Err(Some(c)),
            }
        }
    }
    Ok(log)
}

pub(super) fn run<'a>(
    name: &[u8],
    args: impl Iterator<Item = &'a [u8]>,
    signals: fn() -> io::Result<()>,
    gather: Collect,
) -> i32 {
    let log = match options(args) {
        Ok(log) => log,
        Err(option) => {
            let name = String::from_utf8_lossy(name);
            let err = &mut io::stderr();
            if let Some(c) = option {
                let reason = if c == b'd' {
                    "option requires an argument"
                } else {
                    "unrecognized option"
                };
                let _ = writeln!(err, "{name}: {reason}: {}", char::from(c));
            }
            let _ = writeln!(
                err,
                "Usage: {name} [options]\nOptions:\n\t-S\t\tPrint messages to stdout\n"
            );
            return 1;
        }
    };
    if signals().is_err() {
        log.line(3, format_args!("signal initialization failed"));
        return 255;
    }
    let fd = match device("/dev/random", 8) {
        Ok(fd) => fd,
        Err(e) => {
            log.line(3, format_args!("/dev/random open failed: {e}"));
            return 255;
        }
    };
    let mut started = false;
    let run = feed_until_ready(
        gather,
        |block| {
            // Plain write, not RNDADDENTROPY. No CAP_SYS_ADMIN required and no
            // seed, failed block or upstream estimate can grant kernel credit.
            send(block.0, |b| rustix::io::write(&fd, b))?;
            if !started {
                log.line(6, format_args!("v1.0.2 started."));
                log.line(6, format_args!("native mix only; no entropy credit"));
                started = true;
            }
            Ok(())
        },
        || ready(&fd),
    );
    drop(fd);
    match run {
        Err(Failure::Source(Health::Initialization(code))) => {
            log.line(3, format_args!("jent-rng init failed, err: {code}"))
        }
        Err(Failure::Source(Health::Allocation)) => {
            log.line(3, format_args!("jent-rng alloc failed"))
        }
        Err(Failure::Source(Health::Read)) => log.line(3, format_args!("cannot read entropy")),
        Err(Failure::Mix(e)) => log.line(3, format_args!("error injecting entropy: {e}")),
        Err(Failure::Wait(e)) => log.line(3, format_args!("random readiness failed: {e}")),
        Ok(()) => loop {
            pause();
        },
    }
    255
}

#[cfg(test)]
mod tests {
    use super::*;
    fn healthy(_: &mut [u8; 64]) -> std::result::Result<(), Health> {
        Ok(())
    }

    #[test]
    fn release_options() {
        for (arg, want) in [
            ("-S", Log::Stderr),
            ("-SS", Log::Stderr),
            ("--", Log::Kmsg),
            ("operand", Log::Kmsg),
            ("-", Log::Kmsg),
        ] {
            assert_eq!(options([arg.as_bytes()].into_iter()), Ok(want));
        }
        assert_eq!(options([b"-d".as_slice()].into_iter()), Err(Some(b'd')));
        assert_eq!(options([b"-d".as_slice(), b"1"].into_iter()), Err(None));
        assert_eq!(options([b"-x".as_slice()].into_iter()), Err(Some(b'x')));
    }

    #[test]
    fn failures_are_terminal_and_no_failed_sample_is_mixed() {
        let cases: [(Collect, Health); 3] = [
            (
                |_| Err(Health::Initialization(9)),
                Health::Initialization(9),
            ),
            (|_| Err(Health::Allocation), Health::Allocation),
            (|_| Err(Health::Read), Health::Read),
        ];
        for (source, error) in cases {
            assert_eq!(
                feed_until_ready(source, |_| unreachable!(), || unreachable!()),
                Err(Failure::Source(error))
            );
        }
        assert_eq!(
            feed_until_ready(healthy, |_| Err(Errno::IO), || unreachable!()),
            Err(Failure::Mix(Errno::IO))
        );
        assert_eq!(
            feed_until_ready(healthy, |_| Ok(()), || Err(Errno::NODEV)),
            Err(Failure::Wait(Errno::NODEV))
        );
    }

    #[test]
    fn no_missed_initial_feed_or_duplicate_feed_after_ready() {
        for cold in 0..=1024 {
            let (mut mixed, mut waited) = (0, 0);
            let result = feed_until_ready(
                healthy,
                |b| {
                    mixed += b.0.len();
                    Ok(())
                },
                || {
                    waited += 1;
                    Ok(if waited > cold {
                        Readiness::Ready
                    } else {
                        Readiness::Cold
                    })
                },
            );
            assert_eq!(result, Ok(()));
            assert_eq!(mixed, (cold + 1) * 64);
            assert_eq!(waited, cold + 1);
        }
    }
}
