//! Optional, tightly scoped native mac80211 handler for the pinned profile.
//! The netifd owner alone changes a radio's lifecycle. Workers can only
//! return typed events for the one currently admitted generation.
mod ap;
mod auth;
mod cli;
mod detect;
mod model;
mod phy;
mod radio;
mod runtime;
mod schema;
mod sta;
#[cfg(test)]
mod tests;
mod wdev;

use crate::{wireless, Netifd};
use owrt_ubus::json::Json;
use std::io::{self, Read, Result};
use std::os::fd::AsRawFd;
use std::path::Path;
use std::sync::mpsc;

pub(super) use cli::run;
use runtime::{Event, Job, Request};

/// One MiB accommodates the entire published schema set (~53 KiB), its
/// output and multi-part capabilities, while bounding user-controlled files.
/// Never truncate a configuration and publish a partial result.
const FILE_LIMIT: usize = 1024 * 1024;
fn read(path: &Path) -> Result<String> {
    use std::os::unix::fs::OpenOptionsExt;
    let file = std::fs::File::options()
        .read(true)
        .custom_flags(rustix::fs::OFlags::NONBLOCK.bits() as i32)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(invalid());
    }
    let mut text = String::new();
    file.take(FILE_LIMIT as u64 + 1).read_to_string(&mut text)?;
    if text.len() > FILE_LIMIT {
        return Err(invalid());
    }
    Ok(text)
}
fn invalid() -> io::Error {
    io::Error::from(io::ErrorKind::InvalidData)
}
fn token(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 63
        && !s.starts_with('-')
        && !matches!(s, "." | "..")
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.@+-".contains(&b))
}

#[derive(Default)]
pub(super) struct Control {
    enabled: bool,
    job: Option<Job>,
    helper: Option<mpsc::SyncSender<bool>>,
}

impl Control {
    pub fn discover(&mut self, dir: &Path) -> Vec<wireless::Handler> {
        self.enabled = false;
        wireless::discover_with(dir, |path| {
            let h = schema::discover(path)?;
            self.enabled = true;
            Some(h)
        })
    }
    pub fn selected(&self, script: &Path, driver: &str) -> bool {
        self.enabled
            && driver == "mac80211"
            && script == Path::new(schema::MAC80211)
            && !schema::stock()
    }
    pub fn fd(&self) -> i32 {
        self.job.as_ref().map_or(-1, |j| j.wake.as_raw_fd())
    }
    pub fn helper_done(&mut self, status: i32) -> bool {
        if let Some(reply) = self.helper.take() {
            let _ = reply.try_send(status == 0);
            true
        } else {
            false
        }
    }
    pub fn active(&self) -> bool {
        self.job.is_some()
    }
    pub fn expire(&mut self) -> bool {
        if let Some(job) = self.job.as_mut() {
            job.expired = true;
            self.helper_done(-1);
            true
        } else {
            false
        }
    }
    /// A timeout closes admission, not ownership. The worker must still send
    /// its teardown token and relinquish its writers before a successor starts.
    fn event(&mut self) -> Option<Event> {
        let job = self.job.as_mut()?;
        let _ = job.wake.read(&mut [0u8; 1]);
        let event = match job.events.try_recv() {
            Ok(event) => event,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => Event::Failed(false),
        };
        match event {
            Event::Helper(_, answer) if job.expired => {
                let _ = answer.try_send(false);
                None
            }
            Event::Data(_) => Some(event),
            _ if job.expired => Some(Event::Failed(false)),
            _ => Some(event),
        }
    }
}

impl crate::WRadio {
    fn native_ready(&mut self, ifnames: Vec<(String, String)>, procs: Vec<(i64, String)>) -> bool {
        if self.state != wireless::WState::Setup || !self.autostart {
            return false;
        }
        self.procs = procs;
        self.ifnames = ifnames;
        self.state = wireless::WState::Up;
        true
    }
    fn native_rejected(&mut self) {
        // An invalid old generation must not exhaust the retry budget of
        // a corrected concurrent reload.
        if !self.config_change && self.state == wireless::WState::Setup {
            self.retry = 0;
        }
    }
}

fn status_country<'a>(countries: impl Iterator<Item = &'a str>) -> Option<String> {
    countries.filter(|v| !v.is_empty()).last().map(String::from)
}

impl Netifd {
    pub(super) fn native_start(
        &mut self,
        config: std::sync::Arc<wireless::Generation>,
        previous: Json,
    ) {
        // wifi.hostapd reads every radio and uses the LAST configured country.
        // Snapshot it before dispatch; a reload cannot mutate this generation.
        let country = status_country(self.wireless_devices().filter_map(|r| {
            r.opts.iter().find_map(|(k, v)| match (k.as_str(), v) {
                ("country", wireless::Val::Str(value)) => Some(value.as_str()),
                _ => None,
            })
        }));
        self.dispatch_native(Request::Setup {
            config,
            country,
            previous,
        });
    }
    pub(super) fn native_stop(&mut self, data: Json) {
        self.dispatch_native(Request::Teardown { data });
    }
    fn dispatch_native(&mut self, request: Request) {
        match Job::spawn(request) {
            Ok(job) => {
                self.native.job = Some(job);
                self.wdeadline = Some(crate::now_ms() + 30_000);
            }
            Err(_) => self.wireless_complete(),
        }
    }

    /// The wake FD carries no configuration data. Drain only the current
    /// job's bounded queue. No blocking joins, waits or RPCs on this thread.
    pub(super) fn native_poll(&mut self) {
        let Some((name, op)) = self.wcur.clone() else {
            return;
        };
        let Some(event) = self.native.event() else {
            return;
        };
        match event {
            Event::Helper(argv, answer) => {
                if self.wslot.start_in(&argv, &[], "/").is_err() {
                    let _ = answer.try_send(false);
                } else {
                    self.native.helper = Some(answer);
                }
                return;
            }
            Event::Data(data) => {
                if let Some(r) = self.wradio(&name) {
                    // Even a later failure needs this token for teardown.
                    r.native_generation = true;
                    r.device_data = data;
                }
                return;
            }
            Event::External(config) => {
                self.native.job = None;
                self.wdeadline = None;
                if let Some(r) = self.wradio(&name) {
                    r.native_generation = false;
                }
                self.wireless_external(
                    "mac80211.sh",
                    "mac80211",
                    op,
                    &name,
                    crate::DEFAULT_WIRELESS_DIR,
                    config,
                );
                return;
            }
            Event::Ready { ifnames, procs } => {
                if self
                    .wradio(&name)
                    .is_some_and(|r| r.native_ready(ifnames, procs))
                {
                    self.wireless_mark_up(&name);
                }
            }
            Event::Failed(permanent) => {
                if permanent && op == "setup" {
                    if let Some(r) = self.wradio(&name) {
                        r.native_rejected();
                    }
                }
                crate::logging::log!(Warning, "{name}: native mac80211 {op} failed");
            }
            Event::Stopped => {}
        }
        self.native.job = None;
        if self.native.helper.take().is_some() {
            self.wslot.terminate();
        }
        self.wireless_complete();
    }
}

#[cfg(test)]
pub(crate) use tests::exercise_owner;
