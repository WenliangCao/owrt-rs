//! One transaction owns its XID, retry policy and absolute wakeup.
//! No relative timeout is restarted on an unrelated fd wakeup.
use super::config::{Dhcp, Exchange, Retry};
use super::encode::Xid;
use super::wire::Time;
use std::io;

#[derive(Clone, Copy, Debug)]
enum Stage {
    New,
    Delayed,
    Sent(Attempt),
    /// Due again at once. No answer is accepted until it has been sent.
    Repeat(Attempt),
}
#[derive(Clone, Copy, Debug)]
struct Attempt {
    id: Xid,
    started: Time,
    count: u32,
    interval: u64,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Transaction {
    pub next: Time,
    stage: Stage,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Tick {
    Later,
    Timeout,
    Send(Xid, Time),
}

fn jitter(ms: u64, random: i32, factor: u16) -> i64 {
    let part = i64::from(random) % (10 * i64::from(factor));
    (ms as i64) * part / 10_000
}

fn interval(previous: u64, random: i32, config: Retry, factor: u16, solicit: bool) -> u64 {
    let initial = u64::from(config.initial.get()) * 1000;
    let mut next = if previous == 0 {
        let delta = jitter(initial, random, factor);
        if solicit {
            initial + delta.unsigned_abs().max(1)
        } else {
            initial.saturating_add_signed(delta)
        }
    } else {
        (previous * 2).saturating_add_signed(jitter(previous, random, factor))
    };
    let max = u64::from(config.maximum) * 1000;
    if max != 0 && next >= max {
        next = max.saturating_add_signed(jitter(max, random, factor));
    }
    // A configured MRT of 0 means uncapped backoff. Bound arithmetic
    // and poll duration to one signed Linux timeout; never spin at zero.
    next.clamp(1, i32::MAX as u64)
}

impl Transaction {
    pub fn new(now: Time) -> Self {
        Self {
            next: now,
            stage: Stage::New,
        }
    }
    pub fn count(self) -> u32 {
        if let Stage::Sent(a) | Stage::Repeat(a) = self.stage {
            a.count
        } else {
            0
        }
    }
    /// Send the next message of this transaction now, with the options the
    /// caller has changed. Until it leaves, xid() matches no answer.
    pub fn repeat(&mut self, now: Time) {
        if let Stage::Sent(a) = self.stage {
            self.stage = Stage::Repeat(a);
            self.next = now;
        }
    }
    pub fn xid(self) -> Option<Xid> {
        if let Stage::Sent(a) = self.stage {
            Some(a.id)
        } else {
            None
        }
    }
    pub fn tick(
        &mut self,
        now: Time,
        msg: Exchange,
        config: &Dhcp,
        random: &mut impl FnMut() -> io::Result<[u8; 8]>,
    ) -> io::Result<Tick> {
        if self.next > now {
            return Ok(Tick::Later);
        }
        let profile = config.retry[msg as usize];
        if profile.attempts != 0 && self.count() >= u32::from(profile.attempts) {
            return Ok(Tick::Timeout);
        }
        let bytes = random()?;
        let r = i32::from_ne_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
        if matches!(self.stage, Stage::New) && profile.delay > 0 {
            // The upstream initial delay is one half maximum plus jitter,
            // clipped to the configured interval even for custom factors.
            let delay = u64::from(profile.delay);
            let ms = (500 * delay)
                .saturating_add_signed(jitter(5000 * delay, r, config.random_factor))
                .min(1000 * delay);
            self.next = now.later(ms);
            self.stage = Stage::Delayed;
            return Ok(Tick::Later);
        }
        let (id, started, count, prev) = match self.stage {
            Stage::New | Stage::Delayed => (Xid([bytes[0], bytes[1], bytes[2]]), now, 0, 0),
            Stage::Sent(a) | Stage::Repeat(a) => (a.id, a.started, a.count, a.interval),
        };
        let interval = interval(
            prev,
            r,
            profile,
            config.random_factor,
            msg == Exchange::Solicit,
        );
        self.stage = Stage::Sent(Attempt {
            id,
            started,
            count: count.saturating_add(1),
            interval,
        });
        self.next = now.later(interval);
        Ok(Tick::Send(id, started))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fixed_deadlines_and_retries() {
        let mut t = Transaction::new(Time(100));
        let cfg = Dhcp::default();
        let mut r = || Ok([0; 8]);
        assert_eq!(
            t.tick(Time(100), Exchange::Solicit, &cfg, &mut r).unwrap(),
            Tick::Later
        );
        assert_eq!(t.next, Time(600));
        assert_eq!(
            t.tick(Time(599), Exchange::Solicit, &cfg, &mut r).unwrap(),
            Tick::Later
        );
        assert_eq!(
            t.tick(Time(600), Exchange::Solicit, &cfg, &mut r).unwrap(),
            Tick::Send(Xid([0; 3]), Time(600))
        );
        assert_eq!(t.next, Time(1601));
        assert_eq!(
            t.tick(Time(1601), Exchange::Solicit, &cfg, &mut r).unwrap(),
            Tick::Send(Xid([0; 3]), Time(600))
        );
        assert_eq!(t.next, Time(3603));
        let mut request = Transaction::new(Time(0));
        for n in 1..=10 {
            assert!(matches!(
                request
                    .tick(request.next, Exchange::Request, &cfg, &mut r)
                    .unwrap(),
                Tick::Send(..)
            ));
            assert_eq!(request.count(), n);
        }
        assert_eq!(
            request
                .tick(request.next, Exchange::Request, &cfg, &mut r)
                .unwrap(),
            Tick::Timeout
        );
    }
    #[test]
    fn entropy_failure_does_not_consume_attempt() {
        let mut tx = Transaction::new(Time(0));
        assert!(
            tx.tick(Time(0), Exchange::Renew, &Dhcp::default(), &mut || Err(
                io::Error::other("no entropy")
            ))
            .is_err()
        );
        assert_eq!(tx.count(), 0);
        assert!(tx.xid().is_none());
    }
}
