//! DHCPv6 lease views and the existing odhcpd consumer interfaces.
use crate::config::{Config, HostConfig};
use crate::model::{remaining, Clock, INFINITE};
use owrt_ubus::blob::BlobBuf;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::net::{Ipv6Addr, SocketAddrV6};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LeaseKind {
    Na,
    Pd,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LeaseAddress {
    pub address: Ipv6Addr,
    pub length: u8,
    pub preferred_until: u64,
    pub valid_until: u64,
}

#[derive(Debug, Eq, PartialEq)]
pub struct Lease {
    pub pool: String,
    pub device: String,
    pub interface_index: u32,
    pub duid: Vec<u8>,
    pub iaid: u32,
    pub kind: LeaseKind,
    pub assigned: u64,
    pub prefix_length: u8,
    pub hostname: Option<Vec<u8>>,
    pub hostname_valid: bool,
    pub bound: bool,
    pub is_static: bool,
    pub(crate) configured_host: Option<HostConfig>,
    pub lease_time: u32,
    pub valid_until: u64,
    pub preferred_until: u64,
    pub peer: SocketAddrV6,
    pub addresses: Vec<LeaseAddress>,
}

impl Clone for Lease {
    fn clone(&self) -> Self {
        Self {
            pool: self.pool.clone(),
            device: self.device.clone(),
            interface_index: self.interface_index,
            duid: self.duid.clone(),
            iaid: self.iaid,
            kind: self.kind,
            assigned: self.assigned,
            prefix_length: self.prefix_length,
            hostname: self.hostname.clone(),
            hostname_valid: self.hostname_valid,
            bound: self.bound,
            is_static: self.is_static,
            configured_host: self.configured_host.clone(),
            lease_time: self.lease_time,
            valid_until: self.valid_until,
            preferred_until: self.preferred_until,
            peer: self.peer,
            addresses: self.addresses.clone(),
        }
    }

    /// Reuses this lease's heap buffers. The DHCPv6 rollback snapshot copies
    /// the whole lease table for every request and relies on this.
    fn clone_from(&mut self, source: &Self) {
        let Self {
            pool,
            device,
            interface_index,
            duid,
            iaid,
            kind,
            assigned,
            prefix_length,
            hostname,
            hostname_valid,
            bound,
            is_static,
            configured_host,
            lease_time,
            valid_until,
            preferred_until,
            peer,
            addresses,
        } = source;
        self.pool.clone_from(pool);
        self.device.clone_from(device);
        self.interface_index = *interface_index;
        self.duid.clone_from(duid);
        self.iaid = *iaid;
        self.kind = *kind;
        self.assigned = *assigned;
        self.prefix_length = *prefix_length;
        self.hostname.clone_from(hostname);
        self.hostname_valid = *hostname_valid;
        self.bound = *bound;
        self.is_static = *is_static;
        self.configured_host.clone_from(configured_host);
        self.lease_time = *lease_time;
        self.valid_until = *valid_until;
        self.preferred_until = *preferred_until;
        self.peer = *peer;
        self.addresses.clone_from(addresses);
    }
}

impl Lease {
    pub fn valid(&self, now: u64) -> bool {
        self.valid_until == INFINITE || self.valid_until > now
    }
}

pub fn hostname_valid(name: &[u8]) -> bool {
    !name.is_empty()
        && name.split(|b| *b == b'.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && label[0].is_ascii_alphanumeric()
                && label[label.len() - 1].is_ascii_alphanumeric()
                && label
                    .iter()
                    .all(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b == b'-')
        })
}

const HEX: &[u8; 16] = b"0123456789abcdef";

fn write_hex(text: &mut String, bytes: &[u8]) {
    text.reserve(bytes.len() * 2);
    for &byte in bytes {
        text.push(HEX[(byte >> 4) as usize] as char);
        text.push(HEX[(byte & 0x0f) as usize] as char);
    }
}

pub fn hex(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len() * 2);
    write_hex(&mut text, bytes);
    text
}

fn write_escaped_hostname(text: &mut String, name: &[u8]) {
    text.reserve(name.len());
    for &byte in name {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.') {
            text.push(byte as char);
        } else {
            text.push_str("\\x");
            text.push(HEX[(byte >> 4) as usize] as char);
            text.push(HEX[(byte & 0x0f) as usize] as char);
        }
    }
}

#[cfg(test)]
fn escaped_hostname(name: &[u8]) -> String {
    let mut text = String::with_capacity(name.len());
    write_escaped_hostname(&mut text, name);
    text
}

/// Packed blobmsg fields for `dhcp.ipv6leases`, including empty service devices.
pub fn ubus_leases(leases: &[Lease], devices: &[String], clock: Clock) -> Vec<u8> {
    let mut output = BlobBuf::with_capacity(64 + leases.len().saturating_mul(256));
    let mut scratch = String::with_capacity(64);
    let device = output.msg_open_table("device");
    let mut names: Vec<_> = devices
        .iter()
        .chain(leases.iter().map(|lease| &lease.device))
        .map(String::as_str)
        .collect();
    names.sort_unstable();
    names.dedup();
    for name in names {
        let interface = output.msg_open_table(name);
        let entries = output.msg_open_array("leases");
        for lease in leases
            .iter()
            .filter(|lease| lease.device == name && lease.valid(clock.seconds()))
        {
            let entry = output.msg_open_table("");
            scratch.clear();
            write_hex(&mut scratch, &lease.duid);
            output.msg_string("duid", &scratch);
            output.msg_u32("iaid", lease.iaid);
            output.msg_string_bytes("hostname", lease.hostname.as_deref().unwrap_or_default());
            output.msg_bool("accept-reconf", false);
            if lease.kind == LeaseKind::Na {
                output.msg_u64("assigned", lease.assigned);
            } else {
                output.msg_u32("assigned", lease.assigned as u32);
            }
            let flags = output.msg_open_array("flags");
            if lease.bound {
                output.msg_string("", "bound");
            }
            if lease.is_static {
                output.msg_string("", "static");
            }
            output.msg_close(flags);
            let addresses = output.msg_open_array(if lease.kind == LeaseKind::Na {
                "ipv6-addr"
            } else {
                "ipv6-prefix"
            });
            for address in &lease.addresses {
                if remaining(address.valid_until, clock.seconds()) == 0 {
                    continue;
                }
                let item = output.msg_open_table("");
                scratch.clear();
                let _ = write!(scratch, "{}", address.address);
                output.msg_string("address", &scratch);
                output.msg_u32(
                    "preferred-lifetime",
                    remaining(
                        address
                            .preferred_until
                            .min(lease.preferred_until)
                            .min(lease.valid_until),
                        clock.seconds(),
                    ),
                );
                output.msg_u32(
                    "valid-lifetime",
                    remaining(address.valid_until.min(lease.valid_until), clock.seconds()),
                );
                if address.length != 128 {
                    output.msg_u32("prefix-length", address.length as u32);
                }
                output.msg_close(item);
            }
            output.msg_close(addresses);
            output.msg_u32("valid", remaining(lease.valid_until, clock.seconds()));
            output.msg_close(entry);
        }
        output.msg_close(entries);
        output.msg_close(interface);
    }
    output.msg_close(device);
    output.into_payload()
}

fn state_text(leases: &[Lease], clock: Clock) -> String {
    let mut text = String::with_capacity(leases.len().saturating_mul(96));
    for lease in leases
        .iter()
        .filter(|lease| lease.bound && lease.valid(clock.seconds()))
    {
        let expiry = if lease.valid_until == INFINITE {
            -1
        } else {
            clock.unix_seconds.saturating_add(
                lease
                    .valid_until
                    .saturating_sub(clock.seconds())
                    .min(i64::MAX as u64) as i64,
            )
        };
        text.push_str("# ");
        text.push_str(&lease.device);
        text.push(' ');
        write_hex(&mut text, &lease.duid);
        let _ = write!(text, " {:x} ", lease.iaid);
        if lease.hostname.is_some() && !lease.hostname_valid {
            text.push_str("broken\\x20");
        }
        write_escaped_hostname(&mut text, lease.hostname.as_deref().unwrap_or(b"-"));
        let _ = write!(
            text,
            " {} {:x} {}",
            expiry, lease.assigned, lease.prefix_length
        );
        for address in &lease.addresses {
            if remaining(address.valid_until, clock.seconds()) != 0 {
                let _ = write!(text, " {}/{}", address.address, address.length);
            }
        }
        text.push('\n');
    }
    text
}

// Trigger identity is ordered, byte-preserving and independent of the
// search domain. In particular, a name can count here but fail UTF-8
// conversion when writing host text.
fn host_mapping(leases: &[Lease], now: u64) -> impl Iterator<Item = (Ipv6Addr, &[u8])> {
    named_leases(leases, now).flat_map(move |(lease, name)| {
        lease
            .addresses
            .iter()
            .filter(move |a| remaining(a.valid_until, now) != 0)
            .map(move |a| (a.address, name))
    })
}

fn named_leases(leases: &[Lease], now: u64) -> impl Iterator<Item = (&Lease, &[u8])> {
    leases
        .iter()
        .filter(move |lease| {
            lease.kind == LeaseKind::Na && lease.bound && lease.valid(now) && lease.hostname_valid
        })
        .filter_map(|lease| Some((lease, lease.hostname.as_deref()?)))
}

struct HostFile<'a> {
    domain: Option<&'a str>,
    text: String,
}

fn host_text<'a>(
    leases: &[Lease],
    config: &'a Config,
    clock: Clock,
) -> BTreeMap<&'a str, HostFile<'a>> {
    let mut files = BTreeMap::new();
    for pool in config.pools.iter().filter(|pool| pool.dhcpv6) {
        // Keep the first enabled entry even if the same pool is repeated.
        files.entry(pool.name.as_str()).or_insert_with(|| HostFile {
            domain: pool.domains.first().map(|s| s.trim_end_matches('.')),
            text: String::new(),
        });
    }
    if config.hosts_dir.is_none() {
        // These names can still become stale on a later configuration change.
        return files;
    }
    for (lease, name) in named_leases(leases, clock.seconds()) {
        let Ok(name) = std::str::from_utf8(name) else {
            continue;
        };
        let Some(file) = files.get_mut(lease.pool.as_str()) else {
            continue;
        };
        let text = &mut file.text;
        for address in &lease.addresses {
            if remaining(address.valid_until, clock.seconds()) == 0 {
                continue;
            }
            if let Some(domain) = file.domain {
                let _ = writeln!(text, "{}\t{name}.{domain}\t{name}", address.address);
            } else {
                let _ = writeln!(text, "{}\t{}", address.address, name);
            }
        }
    }
    files
}

fn atomic_write(path: &Path, contents: &[u8]) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("state path has no parent"))?;
    fs::create_dir_all(parent)?;
    let temporary = parent.join(".odhcpd.tmp");
    let mut file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(&temporary)?;
    rustix::fs::fcntl_lock(&file, rustix::fs::FlockOperation::LockExclusive)?;
    file.set_len(0)?;
    if let Err(error) = file
        .write_all(contents)
        .and_then(|()| file.sync_all())
        .and_then(|()| fs::rename(&temporary, path))
    {
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }
    Ok(())
}

#[derive(Default)]
pub struct StateFiles {
    // C hashes just these bytes, excluding deadlines and search domains. Compare
    // directly to preserve that trigger boundary without a crypto dependency.
    published_mapping: Option<Vec<(Ipv6Addr, Vec<u8>)>>,
    // Successful renames can outlive a failed batch. Track only the names
    // we installed in this root, independent of the last complete mapping.
    hosts_directory: Option<PathBuf>,
    installed_hosts: BTreeSet<String>,
    trigger: Option<TriggerRun>,
    trigger_path: Option<PathBuf>,
    trigger_pending: bool,
    trigger_retry_at: Option<u64>,
}

const TRIGGER_TIMEOUT_MS: u64 = 35_000;
const TRIGGER_RETRY_MS: u64 = 1_000;

struct TriggerRun {
    child: Child,
    deadline: u64,
    killed: bool,
}

fn kill_trigger(child: &Child) -> io::Result<()> {
    let pid = i32::try_from(child.id())
        .ok()
        .filter(|pid| *pid > 1)
        .and_then(rustix::process::Pid::from_raw)
        .ok_or_else(|| io::Error::other("invalid lease trigger process group"))?;
    // Each trigger starts its own process group. Kill its synchronous helpers
    // too, while the unreaped direct child still reserves the group leader PID.
    match rustix::process::kill_process_group(pid, rustix::process::Signal::KILL) {
        Ok(()) | Err(rustix::io::Errno::SRCH) => Ok(()),
        Err(error) => Err(error.into()),
    }
}

impl StateFiles {
    pub fn trigger_deadline(&self) -> Option<u64> {
        self.trigger.as_ref().map(|run| run.deadline).or_else(|| {
            (self.published_mapping.is_some() && self.trigger_pending)
                .then_some(self.trigger_retry_at.unwrap_or(0))
        })
    }

    /// At most one callback runs. Repeated updates request one later callback
    /// against the latest files; the protocol loop never waits for a script.
    pub fn poll_trigger(&mut self, config: &Config, clock: Clock) -> io::Result<()> {
        let now = clock.monotonic_ms;
        if self.trigger_path != config.lease_trigger {
            self.trigger_pending =
                config.lease_trigger.is_some() && (self.trigger_pending || self.trigger.is_some());
            self.trigger_path.clone_from(&config.lease_trigger);
            self.trigger_retry_at = None;
            if let Some(run) = &mut self.trigger {
                kill_trigger(&run.child)?;
                run.killed = true;
                run.deadline = now.saturating_add(TRIGGER_RETRY_MS);
            }
        }
        if let Some(run) = &mut self.trigger {
            match run.child.try_wait() {
                Ok(Some(status)) => {
                    self.trigger = None;
                    if !status.success() && self.trigger_path.is_some() {
                        self.trigger_pending = true;
                        self.trigger_retry_at = Some(now.saturating_add(TRIGGER_RETRY_MS));
                    }
                }
                Ok(None) => {
                    if now >= run.deadline {
                        run.deadline = now.saturating_add(TRIGGER_RETRY_MS);
                        if !run.killed {
                            kill_trigger(&run.child)?;
                            run.killed = true;
                            self.trigger_pending = self.trigger_path.is_some();
                            return Err(io::Error::new(
                                io::ErrorKind::TimedOut,
                                "lease trigger exceeded 35 seconds; killed its process group",
                            ));
                        }
                    }
                    return Ok(());
                }
                Err(error) => {
                    run.deadline = now.saturating_add(TRIGGER_RETRY_MS);
                    return Err(error);
                }
            }
        }
        // Continue reaping a running child, but don't launch a pending retry
        // against a partial set of host files.
        if self.published_mapping.is_none()
            || !self.trigger_pending
            || self.trigger_retry_at.is_some_and(|at| now < at)
        {
            return Ok(());
        }
        let Some(path) = &self.trigger_path else {
            self.trigger_pending = false;
            self.trigger_retry_at = None;
            return Ok(());
        };
        match Command::new(path).process_group(0).spawn() {
            Ok(child) => {
                self.trigger = Some(TriggerRun {
                    child,
                    deadline: now.saturating_add(TRIGGER_TIMEOUT_MS),
                    killed: false,
                });
                self.trigger_pending = false;
                self.trigger_retry_at = None;
                Ok(())
            }
            Err(error) => {
                self.trigger_retry_at = Some(now.saturating_add(TRIGGER_RETRY_MS));
                Err(error)
            }
        }
    }

    /// Shutdown only: bounded reaping after killing our own callback group.
    pub fn stop_trigger(&mut self) -> io::Result<()> {
        self.trigger_pending = false;
        self.trigger_retry_at = None;
        self.trigger_path = None;
        let Some(mut run) = self.trigger.take() else {
            return Ok(());
        };
        if run.child.try_wait()?.is_some() {
            return Ok(());
        }
        kill_trigger(&run.child)?;
        let until = Instant::now() + Duration::from_secs(1);
        loop {
            if run.child.try_wait()?.is_some() {
                return Ok(());
            }
            if Instant::now() >= until {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "lease trigger did not exit after SIGKILL",
                ));
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn retire_hosts(
        &mut self,
        directory: &Path,
        hosts: &BTreeMap<&str, HostFile<'_>>,
    ) -> io::Result<()> {
        if self.hosts_directory.as_deref() == Some(directory) {
            let removed: Vec<_> = self
                .installed_hosts
                .iter()
                .filter(|name| !hosts.contains_key(name.as_str()))
                .cloned()
                .collect();
            for name in removed {
                match fs::remove_file(directory.join(format!("odhcpd.hosts.{name}"))) {
                    Ok(()) => {}
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                    Err(error) => return Err(error),
                }
                self.published_mapping = None;
                self.installed_hosts.remove(&name);
            }
        }
        Ok(())
    }

    fn publish_hosts(
        &mut self,
        directory: &Path,
        hosts: &BTreeMap<&str, HostFile<'_>>,
    ) -> io::Result<()> {
        // A succession of different failed generations must not accumulate
        // ever more installed names. Resolve old partials before adding more.
        if self.published_mapping.is_none() {
            self.retire_hosts(directory, hosts)?;
        }
        for (&name, file) in hosts {
            if name.is_empty()
                || name.contains('/')
                || name.contains('\0')
                || name == "."
                || name == ".."
            {
                return Err(io::Error::other("invalid host-file interface name"));
            }
            atomic_write(
                &directory.join(format!("odhcpd.hosts.{name}")),
                file.text.as_bytes(),
            )?;
            // From the first successful rename onwards, even a return to the
            // old mapping must rewrite the whole set before taking the fast path.
            self.published_mapping = None;
            if self.hosts_directory.as_deref() != Some(directory) {
                self.installed_hosts.clear();
                self.hosts_directory = Some(directory.to_owned());
            }
            if !self.installed_hosts.contains(name) {
                self.installed_hosts.insert(name.to_owned());
            }
        }
        self.retire_hosts(directory, hosts)
    }

    /// Returns whether the host mapping was published (including repairs).
    /// Lease deadlines alone do not run the trigger.
    pub fn write(&mut self, config: &Config, leases: &[Lease], clock: Clock) -> io::Result<bool> {
        if let Some(path) = &config.lease_file {
            atomic_write(path, state_text(leases, clock).as_bytes())?;
        }
        let current = || host_mapping(leases, clock.seconds());
        if self.published_mapping.as_ref().is_some_and(|previous| {
            previous
                .iter()
                .map(|(addr, name)| (*addr, name.as_slice()))
                .eq(current())
        }) {
            self.poll_trigger(config, clock)?;
            return Ok(false);
        }
        let mapping = current()
            .map(|(addr, name)| (addr, name.to_vec()))
            .collect();
        let hosts = host_text(leases, config, clock);
        if let Some(directory) = &config.hosts_dir {
            self.publish_hosts(directory, &hosts)?;
        } else {
            self.hosts_directory = None;
            self.installed_hosts.clear();
        }
        self.published_mapping = Some(mapping);
        self.trigger_pending = config.lease_trigger.is_some();
        self.poll_trigger(config, clock)?;
        Ok(true)
    }
}

impl Drop for StateFiles {
    fn drop(&mut self) {
        let _ = self.stop_trigger();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::PoolConfig;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn state_hostname_cannot_inject_a_second_record() {
        assert_eq!(
            escaped_hostname(b"x\n# forged name\xff"),
            "x\\x0a\\x23\\x20forged\\x20name\\xff"
        );
        assert!(!hostname_valid(b"x\n# forged"));
        assert!(hostname_valid(b"my_host-2"));
        assert!(!hostname_valid(b"-host"));
        assert!(!hostname_valid(&[b'x'; 64]));
    }

    #[test]
    fn clone_from_equals_clone_and_reuses_buffers() {
        let source = Lease {
            pool: "lan".into(),
            device: "br-lan".into(),
            interface_index: 7,
            duid: vec![0, 3, 0, 1, 2, 0, 0, 0, 0, 2],
            iaid: 0x123,
            kind: LeaseKind::Pd,
            assigned: 0x9ed,
            prefix_length: 62,
            hostname: Some(b"client".to_vec()),
            hostname_valid: true,
            bound: true,
            is_static: true,
            configured_host: Some(HostConfig {
                host_id: 9,
                hostname: Some("client".into()),
                ..HostConfig::default()
            }),
            lease_time: 43200,
            valid_until: 5500,
            preferred_until: 2800,
            peer: "[fe80::2]:546".parse().unwrap(),
            addresses: vec![LeaseAddress {
                address: "2001:db8::".parse().unwrap(),
                length: 62,
                preferred_until: 2800,
                valid_until: 5500,
            }],
        };
        let mut target = Lease {
            pool: "guest-network".into(),
            device: "br-guest".into(),
            interface_index: 9,
            duid: vec![1; 20],
            iaid: 1,
            kind: LeaseKind::Na,
            assigned: 1,
            prefix_length: 128,
            hostname: None,
            hostname_valid: false,
            bound: false,
            is_static: false,
            configured_host: None,
            lease_time: 1,
            valid_until: 1,
            preferred_until: 1,
            peer: "[fe80::9]:546".parse().unwrap(),
            addresses: Vec::new(),
        };
        let pool_buffer = target.pool.as_ptr();
        let duid_buffer = target.duid.as_ptr();
        target.clone_from(&source);
        assert_eq!(target, source.clone());
        assert_eq!(target.pool.as_ptr(), pool_buffer);
        assert_eq!(target.duid.as_ptr(), duid_buffer);
    }

    fn stable_lease() -> Lease {
        Lease {
            pool: "lan".into(),
            device: "br-lan".into(),
            interface_index: 7,
            duid: vec![0, 3, 0, 1, 2, 0, 0, 0, 0, 2],
            iaid: 0x123,
            kind: LeaseKind::Na,
            assigned: 0x9ed,
            prefix_length: 128,
            hostname: Some(b"client".to_vec()),
            hostname_valid: true,
            bound: true,
            is_static: false,
            configured_host: None,
            lease_time: 43200,
            valid_until: 5500,
            preferred_until: 2800,
            peer: "[fe80::2]:546".parse().unwrap(),
            addresses: vec![LeaseAddress {
                address: "2001:db8::9ed".parse().unwrap(),
                length: 128,
                preferred_until: 2800,
                valid_until: 5500,
            }],
        }
    }

    #[test]
    fn partial_host_generation_cannot_mask_a_return_to_the_previous_mapping() {
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let root = std::env::temp_dir().join(format!("odhcpd-host-retry-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let directory = Cleanup(root);
        let host_path = |name| directory.0.join(format!("odhcpd.hosts.{name}"));
        let pool = |name| {
            let mut pool = PoolConfig::new(name);
            pool.dhcpv6 = true;
            pool
        };
        let clock = Clock {
            monotonic_ms: 100_000,
            unix_seconds: 2_000_000_000,
        };
        let config = Config {
            pools: vec![pool("lan")],
            hosts_dir: Some(directory.0.clone()),
            ..Config::default()
        };
        let mut files = StateFiles::default();
        let lease = stable_lease();
        let original = std::slice::from_ref(&lease);
        assert!(files.write(&config, original, clock).unwrap());
        let before = fs::read(host_path("lan")).unwrap();
        let mut next = config.clone();
        next.pools.extend([pool("guest"), pool("zzz")]);
        let mut changed = lease.clone();
        changed.hostname = Some(b"new".to_vec());
        // guest and lan are installed before the last rename fails.
        fs::create_dir(host_path("zzz")).unwrap();
        for _ in 0..2 {
            assert!(files
                .write(&next, std::slice::from_ref(&changed), clock)
                .is_err());
            assert_ne!(fs::read(host_path("lan")).unwrap(), before);
            assert!(host_path("guest").is_file());
            assert!(!directory.0.join(".odhcpd.tmp").exists());
        }
        // An older queued callback must not race publication of this prefix.
        files.trigger_pending = true;
        assert!(files.trigger_deadline().is_none());
        let mut next_retry = next.clone();
        next_retry.pools.retain(|p| p.name != "guest");
        next_retry.pools.push(pool("extra"));
        assert!(files
            .write(&next_retry, std::slice::from_ref(&changed), clock)
            .is_err());
        assert!(!host_path("guest").exists() && host_path("extra").is_file());
        fs::remove_dir(host_path("zzz")).unwrap();
        // Lease churn has returned to the old mapping by retry time.
        assert!(files.write(&config, original, clock).unwrap());
        assert_eq!(fs::read(host_path("lan")).unwrap(), before);
        assert!(!host_path("guest").exists() && !host_path("extra").exists());
        assert!(!files.trigger_pending);
        assert!(!files.write(&config, original, clock).unwrap());

        // The inverse failure: removal can succeed for only a prefix.
        assert!(files.write(&next, &[changed], clock).unwrap());
        fs::remove_file(host_path("zzz")).unwrap();
        fs::create_dir(host_path("zzz")).unwrap();
        let empty = Config {
            pools: vec![],
            ..config.clone()
        };
        assert!(files.write(&empty, &[], clock).is_err());
        assert!(!host_path("guest").exists() && !host_path("lan").exists());
        fs::remove_dir(host_path("zzz")).unwrap();
        let mut again = lease.clone();
        again.hostname = Some(b"new".to_vec());
        assert!(files.write(&next, &[again], clock).unwrap());
        assert!(["guest", "lan", "zzz"]
            .iter()
            .all(|name| host_path(name).is_file()));

        // Names installed in one root never authorize deletion in another.
        let alternate = directory.0.join("alternate");
        fs::create_dir(&alternate).unwrap();
        let unrelated = alternate.join("odhcpd.hosts.guest");
        fs::write(&unrelated, "unrelated").unwrap();
        let moved = Config {
            hosts_dir: Some(alternate),
            ..config
        };
        assert!(files.write(&moved, original, clock).unwrap());
        assert_eq!(fs::read(unrelated).unwrap(), b"unrelated");
    }

    #[test]
    fn lifetime_renewal_does_not_republish_hosts_or_spawn_trigger() {
        let directory =
            std::env::temp_dir().join(format!("odhcpd-statefile-test-{}", std::process::id()));
        fs::create_dir(&directory).unwrap();
        let result = std::panic::catch_unwind(|| {
            let trigger = directory.join("trigger");
            let count = directory.join("count");
            fs::write(
                &trigger,
                format!("#!/bin/sh\nprintf x >> '{}'\n", count.display()),
            )
            .unwrap();
            fs::set_permissions(&trigger, fs::Permissions::from_mode(0o700)).unwrap();
            let mut pool = PoolConfig::new("lan");
            pool.dhcpv6 = true;
            let config = Config {
                pools: vec![pool],
                lease_file: Some(directory.join("leases")),
                hosts_dir: Some(directory.join("hosts")),
                lease_trigger: Some(trigger),
                ..Config::default()
            };
            let clock = Clock {
                monotonic_ms: 100_000,
                unix_seconds: 2_000_000_000,
            };
            let mut lease = stable_lease();
            let mut files = StateFiles::default();
            assert!(files.write(&config, &[lease.clone()], clock).unwrap());
            if let Some(run) = &mut files.trigger {
                run.child.wait().unwrap();
            }
            let first_hosts = fs::read(directory.join("hosts/odhcpd.hosts.lan")).unwrap();
            lease.valid_until += 100;
            lease.preferred_until += 100;
            lease.addresses[0].valid_until += 100;
            assert!(!files.write(&config, &[lease.clone()], clock).unwrap());
            assert_eq!(fs::read(&count).unwrap(), b"x");
            assert_eq!(
                fs::read(directory.join("hosts/odhcpd.hosts.lan")).unwrap(),
                first_hosts
            );
            assert!(fs::read_to_string(directory.join("leases"))
                .unwrap()
                .contains("2000005500"));
            lease.addresses.clear();
            assert!(files.write(&config, &[lease], clock).unwrap());
            if let Some(run) = &mut files.trigger {
                run.child.wait().unwrap();
            }
            assert_eq!(fs::read(&count).unwrap(), b"xx");
            assert!(fs::read(directory.join("hosts/odhcpd.hosts.lan"))
                .unwrap()
                .is_empty());
        });
        fs::remove_dir_all(directory).unwrap();
        result.unwrap();
    }
}
