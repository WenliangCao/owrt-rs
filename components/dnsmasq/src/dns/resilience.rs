//! Adaptive upstream resilience state. This module is deliberately pure: all
//! time is supplied by its caller and every transport has an independent table.

use super::forward::ServerId;
use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::fmt;
use std::net::SocketAddr;
use std::path::Path;

pub const DEFAULT_RESILIENCE_CONFIG_PATH: &str = "/etc/owrt-dnsmasq-resilience.conf";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResilienceConfig {
    pub enabled: bool,
    pub hedge_delay_ms: u32,
    pub max_hedges: u8,
    pub prefer_ipv6: bool,
    pub ipv6_bonus_ms: u32,
    pub tcp_connect_timeout_ms: u32,
    pub circuit_open_failures: u8,
    pub circuit_base_cooldown_ms: u32,
    pub circuit_max_cooldown_ms: u32,
    pub prefetch_threshold_pct: u8,
    pub prefetch_max_lead_secs: u32,
}

impl ResilienceConfig {
    pub fn disabled() -> Self {
        Self {
            enabled: false,
            hedge_delay_ms: 100,
            max_hedges: 1,
            prefer_ipv6: true,
            ipv6_bonus_ms: 10,
            tcp_connect_timeout_ms: 1200,
            circuit_open_failures: 2,
            circuit_base_cooldown_ms: 30_000,
            circuit_max_cooldown_ms: 300_000,
            prefetch_threshold_pct: 10,
            prefetch_max_lead_secs: 30,
        }
    }

    pub fn recommended() -> Self {
        Self {
            enabled: true,
            ..Self::disabled()
        }
    }

    pub fn validate(&self) -> Result<(), ResilienceConfigError> {
        fn range(
            name: &str,
            value: u64,
            range: std::ops::RangeInclusive<u64>,
        ) -> Result<(), ResilienceConfigError> {
            if range.contains(&value) {
                Ok(())
            } else {
                Err(ResilienceConfigError::new(format!(
                    "{name} must be in {}..={}",
                    range.start(),
                    range.end()
                )))
            }
        }
        if self.hedge_delay_ms != 0 {
            range("hedge_delay_ms", self.hedge_delay_ms.into(), 10..=5000)?;
        }
        range("max_hedges", self.max_hedges.into(), 0..=2)?;
        range("ipv6_bonus_ms", self.ipv6_bonus_ms.into(), 0..=500)?;
        range(
            "tcp_connect_timeout_ms",
            self.tcp_connect_timeout_ms.into(),
            100..=10_000,
        )?;
        range(
            "circuit_open_failures",
            self.circuit_open_failures.into(),
            1..=20,
        )?;
        range(
            "circuit_base_cooldown_ms",
            self.circuit_base_cooldown_ms.into(),
            100..=300_000,
        )?;
        range(
            "circuit_max_cooldown_ms",
            self.circuit_max_cooldown_ms.into(),
            u64::from(self.circuit_base_cooldown_ms)..=3_600_000,
        )?;
        range(
            "prefetch_threshold_pct",
            self.prefetch_threshold_pct.into(),
            0..=50,
        )?;
        range(
            "prefetch_max_lead_secs",
            self.prefetch_max_lead_secs.into(),
            1..=300,
        )?;
        Ok(())
    }

    pub fn from_env_str(spec: &str) -> Result<Self, ResilienceConfigError> {
        let spec = spec.trim();
        if spec.is_empty() || matches!(spec, "0" | "false" | "off" | "disabled") {
            return Ok(Self::disabled());
        }
        if matches!(spec, "1" | "true" | "on" | "enabled") {
            return Ok(Self::recommended());
        }
        let mut config = Self::recommended();
        Self::apply_pairs(&mut config, spec.split(','), false)?;
        config.validate()?;
        Ok(config)
    }

    pub fn from_config_text(text: &str) -> Result<Self, ResilienceConfigError> {
        let mut pairs = Vec::new();
        let mut explicit_enable = None;
        let mut saw_tuning = false;
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            for pair in line.split(',') {
                let pair = pair.trim();
                if pair.is_empty() {
                    continue;
                }
                if let Some((key, value)) = pair.split_once('=') {
                    if key.trim() == "enabled" {
                        let enabled = match value.trim() {
                            "1" | "true" | "on" | "yes" => true,
                            "0" | "false" | "off" | "no" => false,
                            _ => {
                                return Err(ResilienceConfigError::new("enabled must be boolean"));
                            }
                        };
                        explicit_enable = Some(enabled && explicit_enable != Some(false));
                        continue;
                    }
                }
                saw_tuning = true;
                pairs.push(pair);
            }
        }
        if explicit_enable == Some(false) || (!saw_tuning && explicit_enable != Some(true)) {
            return Ok(Self::disabled());
        }
        let mut config = Self::recommended();
        Self::apply_pairs(&mut config, pairs.into_iter(), true)?;
        config.validate()?;
        Ok(config)
    }

    pub fn load_from_env_or_file(
        env_value: Option<&str>,
        file_path: &Path,
    ) -> Result<Self, ResilienceConfigError> {
        if let Some(spec) = env_value {
            return Self::from_env_str(spec);
        }
        match std::fs::read_to_string(file_path) {
            Ok(text) => Self::from_config_text(&text),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::disabled()),
            Err(error) => Err(ResilienceConfigError::new(format!(
                "cannot read {}: {error}",
                file_path.display()
            ))),
        }
    }

    fn apply_pairs<'a>(
        config: &mut Self,
        pairs: impl Iterator<Item = &'a str>,
        allow_enabled: bool,
    ) -> Result<(), ResilienceConfigError> {
        for pair in pairs {
            let (key, value) = pair
                .split_once('=')
                .ok_or_else(|| ResilienceConfigError::new(format!("invalid setting {pair:?}")))?;
            let key = key.trim();
            let value = value.trim();
            let number = || {
                value.parse::<u32>().map_err(|_| {
                    ResilienceConfigError::new(format!("invalid numeric value for {key}"))
                })
            };
            match key {
                "enabled" if allow_enabled => {}
                "hedge_ms" | "hedge_delay_ms" => config.hedge_delay_ms = number()?,
                "max_hedges" => {
                    config.max_hedges = number()?
                        .try_into()
                        .map_err(|_| ResilienceConfigError::new("max_hedges out of range"))?;
                }
                "prefer_ipv6" => {
                    config.prefer_ipv6 = match value {
                        "1" | "true" | "on" | "yes" => true,
                        "0" | "false" | "off" | "no" => false,
                        _ => return Err(ResilienceConfigError::new("prefer_ipv6 must be boolean")),
                    };
                }
                "ipv6_bonus_ms" => config.ipv6_bonus_ms = number()?,
                "tcp_connect_ms" | "tcp_connect_timeout_ms" => {
                    config.tcp_connect_timeout_ms = number()?
                }
                "circuit_failures" | "circuit_open_failures" => {
                    config.circuit_open_failures = number()?
                        .try_into()
                        .map_err(|_| ResilienceConfigError::new("circuit_failures out of range"))?;
                }
                "circuit_cooldown_ms" => config.circuit_base_cooldown_ms = number()?,
                "circuit_max_cooldown_ms" => config.circuit_max_cooldown_ms = number()?,
                "prefetch_pct" | "prefetch_threshold_pct" => {
                    config.prefetch_threshold_pct = number()?
                        .try_into()
                        .map_err(|_| ResilienceConfigError::new("prefetch_pct out of range"))?;
                }
                "prefetch_max_secs" | "prefetch_max_lead_secs" => {
                    config.prefetch_max_lead_secs = number()?
                }
                _ => {
                    return Err(ResilienceConfigError::new(format!(
                        "unknown resilience key {key:?}"
                    )))
                }
            }
        }
        Ok(())
    }
}

impl Default for ResilienceConfig {
    fn default() -> Self {
        Self::disabled()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResilienceConfigError {
    message: String,
}

impl ResilienceConfigError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for ResilienceConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}
impl Error for ResilienceConfigError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ServerHealthSnapshot {
    pub ewma_rtt_ms: Option<u32>,
    pub success_rate_permille: u16,
    pub consecutive_failures: u32,
    pub circuit_open: bool,
}

#[derive(Debug, Clone, Copy)]
struct ServerHealth {
    ewma_rtt_ms: Option<u32>,
    success_rate_permille: u16,
    consecutive_failures: u32,
    circuit_open_until_ms: Option<u64>,
    half_open_probe_until_ms: Option<u64>,
    open_count: u32,
}

impl Default for ServerHealth {
    fn default() -> Self {
        Self {
            ewma_rtt_ms: None,
            success_rate_permille: 1000,
            consecutive_failures: 0,
            circuit_open_until_ms: None,
            half_open_probe_until_ms: None,
            open_count: 0,
        }
    }
}

impl ServerHealth {
    fn success(&mut self, rtt_ms: u32) {
        let sample = rtt_ms.clamp(1, 10_000);
        self.ewma_rtt_ms = Some(match self.ewma_rtt_ms {
            Some(old) => (old.saturating_mul(3).saturating_add(sample)) / 4,
            None => sample,
        });
        self.success_rate_permille =
            ((u32::from(self.success_rate_permille) * 3 + 1000) / 4).min(1000) as u16;
        self.consecutive_failures = 0;
        self.open_count = 0;
        self.circuit_open_until_ms = None;
        self.half_open_probe_until_ms = None;
    }

    fn hedged_outpaced(&mut self, waited_ms: u32) {
        let sample = waited_ms
            .saturating_add(waited_ms.max(100))
            .clamp(1, 10_000);
        self.ewma_rtt_ms = Some(match self.ewma_rtt_ms {
            Some(old) => (old.saturating_mul(3).saturating_add(sample)) / 4,
            None => sample,
        });
    }

    fn failure(&mut self, config: ResilienceConfig, now_ms: u64) {
        self.success_rate_permille = ((u32::from(self.success_rate_permille) * 3) / 4) as u16;
        self.consecutive_failures = self.consecutive_failures.saturating_add(1);
        if self.consecutive_failures >= u32::from(config.circuit_open_failures) {
            let cooldown = (u64::from(config.circuit_base_cooldown_ms) << self.open_count.min(4))
                .min(u64::from(config.circuit_max_cooldown_ms));
            self.circuit_open_until_ms = Some(now_ms.saturating_add(cooldown));
            self.open_count = self.open_count.saturating_add(1);
            self.half_open_probe_until_ms = None;
        }
    }

    fn circuit_open(&self, now_ms: u64) -> bool {
        self.circuit_open_until_ms
            .is_some_and(|until| now_ms < until)
    }

    fn cooldown_expired(&self, now_ms: u64) -> bool {
        self.circuit_open_until_ms
            .is_some_and(|until| now_ms >= until)
    }

    fn half_open_available(&self, now_ms: u64) -> bool {
        self.cooldown_expired(now_ms)
            && !self
                .half_open_probe_until_ms
                .is_some_and(|until| now_ms < until)
    }

    fn score(&self, addr: SocketAddr, config: ResilienceConfig) -> u32 {
        let family_penalty = if config.prefer_ipv6 && addr.is_ipv4() {
            config.ipv6_bonus_ms
        } else {
            0
        };
        self.ewma_rtt_ms
            .unwrap_or(40)
            .saturating_add(u32::from(1000 - self.success_rate_permille) * 2)
            .saturating_add(family_penalty)
    }

    fn snapshot(&self, now_ms: u64) -> ServerHealthSnapshot {
        ServerHealthSnapshot {
            ewma_rtt_ms: self.ewma_rtt_ms,
            success_rate_permille: self.success_rate_permille,
            consecutive_failures: self.consecutive_failures,
            circuit_open: self.circuit_open(now_ms),
        }
    }
}

#[derive(Debug, Clone)]
pub struct UpstreamHealthTracker {
    config: ResilienceConfig,
    udp: HashMap<SocketAddr, ServerHealth>,
    tcp: HashMap<SocketAddr, ServerHealth>,
}

impl UpstreamHealthTracker {
    pub fn new(config: ResilienceConfig) -> Self {
        Self {
            config,
            udp: HashMap::new(),
            tcp: HashMap::new(),
        }
    }

    pub fn config(&self) -> ResilienceConfig {
        self.config
    }

    pub fn set_config(&mut self, config: ResilienceConfig) {
        self.config = config;
    }

    pub fn record_udp_success(&mut self, addr: SocketAddr, rtt_ms: u32) {
        self.udp.entry(addr).or_default().success(rtt_ms);
    }

    pub fn record_udp_failure(&mut self, addr: SocketAddr, now_ms: u64) {
        let config = self.config;
        self.udp.entry(addr).or_default().failure(config, now_ms);
    }

    pub fn record_udp_hedged_outpaced(&mut self, addr: SocketAddr, waited_ms: u32) {
        self.udp.entry(addr).or_default().hedged_outpaced(waited_ms);
    }

    pub fn record_tcp_success(&mut self, addr: SocketAddr, rtt_ms: u32) {
        self.tcp.entry(addr).or_default().success(rtt_ms);
    }

    pub fn record_tcp_failure(&mut self, addr: SocketAddr, now_ms: u64) {
        let config = self.config;
        self.tcp.entry(addr).or_default().failure(config, now_ms);
    }

    pub fn rank_udp(
        &mut self,
        candidates: &[(ServerId, SocketAddr)],
        exclude: &[ServerId],
        now_ms: u64,
        allow_open_fallback: bool,
    ) -> Vec<ServerId> {
        let mut ranked = self.rank_inner(&self.udp, candidates, now_ms, false);
        ranked.retain(|(id, _, _, _, _)| !exclude.contains(id));
        ranked.sort_by_key(|(_, tier, score, until, index)| {
            (*tier, if *tier == 1 { *until } else { 0 }, *score, *index)
        });
        if !allow_open_fallback {
            ranked.retain(|(_, tier, _, _, _)| *tier == 0);
        }
        if let Some((first, _, _, _, _)) = ranked.first().copied() {
            if let Some((_, addr)) = candidates.iter().find(|(id, _)| *id == first) {
                if let Some(health) = self.udp.get_mut(addr) {
                    if health.half_open_available(now_ms) {
                        health.half_open_probe_until_ms = Some(now_ms.saturating_add(2_000));
                    }
                }
            }
        }
        ranked.into_iter().map(|(id, _, _, _, _)| id).collect()
    }

    pub fn rank_tcp_readonly(
        &self,
        candidates: &[(ServerId, SocketAddr)],
        now_ms: u64,
    ) -> Vec<ServerId> {
        let mut ranked = self.rank_inner(&self.tcp, candidates, now_ms, true);
        ranked.sort_by_key(|(_, tier, score, until, index)| {
            (*tier, if *tier == 1 { *until } else { 0 }, *score, *index)
        });
        ranked.into_iter().map(|(id, _, _, _, _)| id).collect()
    }

    fn rank_inner(
        &self,
        table: &HashMap<SocketAddr, ServerHealth>,
        candidates: &[(ServerId, SocketAddr)],
        now_ms: u64,
        readonly: bool,
    ) -> Vec<(ServerId, u8, u32, u64, usize)> {
        candidates
            .iter()
            .enumerate()
            .map(|(index, (id, addr))| {
                let health = table.get(addr).copied().unwrap_or_default();
                let expired = health.cooldown_expired(now_ms);
                let half_open = if readonly {
                    expired
                } else {
                    health.half_open_available(now_ms)
                };
                let open = health.circuit_open(now_ms) || (expired && !half_open);
                let tier = if open { 1 } else { 0 };
                let until = health.circuit_open_until_ms.unwrap_or(u64::MAX);
                (*id, tier, health.score(*addr, self.config), until, index)
            })
            .collect()
    }

    pub fn retain_addresses(&mut self, live: &HashSet<SocketAddr>) {
        self.udp.retain(|addr, _| live.contains(addr));
        self.tcp.retain(|addr, _| live.contains(addr));
    }

    pub fn udp_snapshot(&self, addr: SocketAddr, now_ms: u64) -> Option<ServerHealthSnapshot> {
        self.udp.get(&addr).map(|health| health.snapshot(now_ms))
    }

    pub fn tcp_snapshot(&self, addr: SocketAddr, now_ms: u64) -> Option<ServerHealthSnapshot> {
        self.tcp.get(&addr).map(|health| health.snapshot(now_ms))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, Ipv6Addr, SocketAddrV4, SocketAddrV6};

    fn v4(last: u8) -> SocketAddr {
        SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::new(10, 0, 0, last), 53))
    }
    fn v6(last: u8) -> SocketAddr {
        SocketAddr::V6(SocketAddrV6::new(
            Ipv6Addr::LOCALHOST,
            53,
            0,
            u32::from(last),
        ))
    }

    #[test]
    fn config_defaults_env_words_validation_and_key_value_parse() {
        assert!(!ResilienceConfig::default().enabled);
        assert_eq!(
            ResilienceConfig::from_env_str("").unwrap(),
            ResilienceConfig::disabled()
        );
        assert_eq!(
            ResilienceConfig::from_env_str("off").unwrap(),
            ResilienceConfig::disabled()
        );
        assert_eq!(
            ResilienceConfig::from_env_str("true").unwrap(),
            ResilienceConfig::recommended()
        );
        let parsed = ResilienceConfig::from_env_str(
            "hedge_ms=35,max_hedges=2,prefer_ipv6=false,ipv6_bonus_ms=20,tcp_connect_ms=900,circuit_failures=3,circuit_cooldown_ms=1000,circuit_max_cooldown_ms=4000,prefetch_pct=5,prefetch_max_secs=10",
        )
        .unwrap();
        assert_eq!(parsed.hedge_delay_ms, 35);
        assert_eq!(parsed.max_hedges, 2);
        assert!(!parsed.prefer_ipv6);
        assert_eq!(parsed.circuit_open_failures, 3);
        assert!(ResilienceConfig::from_env_str("unknown=1").is_err());
        assert!(ResilienceConfig::from_env_str("hedge_ms=1").is_err());
        assert!(ResilienceConfig::from_env_str("prefetch_pct=51").is_err());
    }

    #[test]
    fn ewma_converges_and_loss_demotes_server() {
        let mut tracker = UpstreamHealthTracker::new(ResilienceConfig::recommended());
        tracker.record_udp_success(v4(1), 100);
        tracker.record_udp_success(v4(1), 100);
        assert_eq!(
            tracker.udp_snapshot(v4(1), 0).unwrap().ewma_rtt_ms,
            Some(100)
        );
        for _ in 0..6 {
            tracker.record_udp_failure(v4(1), 1);
            tracker.record_udp_success(v4(2), 20);
        }
        let candidates = [(ServerId(1), v4(1)), (ServerId(2), v4(2))];
        assert_eq!(
            tracker.rank_udp(&candidates, &[], 1, true),
            vec![ServerId(2), ServerId(1)]
        );
    }

    #[test]
    fn ipv6_tiebreak_does_not_prefer_broken_ipv6_over_healthy_ipv4() {
        let mut config = ResilienceConfig::recommended();
        config.circuit_open_failures = 20;
        let mut tracker = UpstreamHealthTracker::new(config);
        tracker.record_udp_success(v4(1), 40);
        tracker.record_udp_success(v6(2), 40);
        let candidates = [(ServerId(1), v4(1)), (ServerId(2), v6(2))];
        assert_eq!(tracker.rank_udp(&candidates, &[], 0, true)[0], ServerId(2));
        tracker.record_udp_failure(v6(2), 0);
        tracker.record_udp_failure(v6(2), 0);
        tracker.record_udp_failure(v6(2), 0);
        assert_eq!(tracker.rank_udp(&candidates, &[], 0, true)[0], ServerId(1));
    }

    #[test]
    fn udp_and_tcp_health_are_isolated() {
        let mut tracker = UpstreamHealthTracker::new(ResilienceConfig::recommended());
        tracker.record_tcp_failure(v4(1), 0);
        tracker.record_tcp_failure(v4(1), 1);
        assert!(tracker.tcp_snapshot(v4(1), 2).unwrap().circuit_open);
        assert!(tracker.udp_snapshot(v4(1), 2).is_none());
    }

    #[test]
    fn circuit_backoff_half_open_single_probe_and_recovery() {
        let mut config = ResilienceConfig::recommended();
        config.circuit_base_cooldown_ms = 100;
        config.circuit_max_cooldown_ms = 1_000;
        let mut tracker = UpstreamHealthTracker::new(config);
        tracker.record_udp_failure(v4(1), 0);
        tracker.record_udp_failure(v4(1), 1);
        assert!(tracker.udp_snapshot(v4(1), 2).unwrap().circuit_open);
        let candidates = [(ServerId(1), v4(1)), (ServerId(2), v4(2))];
        assert_eq!(tracker.rank_udp(&candidates, &[], 50, true)[0], ServerId(2));
        // An expired circuit is probe-eligible, but the same scoring tier still
        // applies when a healthy server is objectively better. A single-server
        // candidate set deterministically acquires the half-open lease.
        assert_eq!(
            tracker.rank_udp(&candidates, &[], 101, true)[0],
            ServerId(2)
        );
        assert_eq!(
            tracker.rank_udp(&[(ServerId(1), v4(1))], &[], 101, true)[0],
            ServerId(1)
        );
        // The half-open lease prevents a concurrent stampede while the first
        // probe is outstanding.
        assert_eq!(
            tracker.rank_udp(&candidates, &[], 102, true)[0],
            ServerId(2)
        );
        // A failed half-open probe reopens with exponential backoff. The
        // first cooldown was 100ms; this one is 200ms (until 302).
        tracker.record_udp_failure(v4(1), 102);
        assert!(tracker.udp_snapshot(v4(1), 103).unwrap().circuit_open);
        let before_backoff = tracker.rank_udp(&candidates, &[], 202, false);
        assert!(!before_backoff.contains(&ServerId(1)));
        let after_backoff = tracker.rank_udp(&candidates, &[], 302, false);
        assert!(after_backoff.contains(&ServerId(1)));

        tracker.record_udp_success(v4(1), 12);
        assert!(!tracker.udp_snapshot(v4(1), 303).unwrap().circuit_open);
        assert_eq!(
            tracker
                .udp_snapshot(v4(1), 303)
                .unwrap()
                .consecutive_failures,
            0
        );
    }

    #[test]
    fn open_circuits_are_filtered_while_healthy_server_exists() {
        let mut tracker = UpstreamHealthTracker::new(ResilienceConfig::recommended());
        tracker.record_udp_failure(v4(1), 0);
        tracker.record_udp_failure(v4(1), 1);
        let candidates = [(ServerId(1), v4(1)), (ServerId(2), v4(2))];
        assert_eq!(
            tracker.rank_udp(&candidates, &[], 2, true),
            vec![ServerId(2), ServerId(1)]
        );
        assert_eq!(
            tracker.rank_udp(&candidates, &[], 2, false),
            vec![ServerId(2)]
        );
    }

    #[test]
    fn all_open_servers_remain_available_as_ordered_fallback() {
        let mut tracker = UpstreamHealthTracker::new(ResilienceConfig::recommended());
        for last in [1, 2] {
            tracker.record_udp_failure(v4(last), 0);
            tracker.record_udp_failure(v4(last), 1);
        }
        tracker.record_udp_failure(v4(2), 2);
        tracker.record_udp_success(v4(2), 30);
        tracker.record_udp_failure(v4(2), 3);
        tracker.record_udp_failure(v4(2), 4);
        let candidates = [(ServerId(1), v4(1)), (ServerId(2), v4(2))];
        let ranked = tracker.rank_udp(&candidates, &[], 5, true);
        assert_eq!(ranked.len(), 2);
        assert_eq!(ranked[0], ServerId(1));
        assert!(tracker.rank_udp(&candidates, &[], 5, false).is_empty());
    }
    #[test]
    fn config_file_multiline_comments_and_commas_parse() {
        let config = ResilienceConfig::from_config_text(
            "# comment\n\nhedge_delay_ms=35\nmax_hedges=2, prefer_ipv6=0\n# another\n",
        )
        .unwrap();
        assert!(config.enabled);
        assert_eq!(config.hedge_delay_ms, 35);
        assert_eq!(config.max_hedges, 2);
        assert!(!config.prefer_ipv6);
    }

    #[test]
    fn config_file_enabled_zero_disables() {
        let config = ResilienceConfig::from_config_text("hedge_delay_ms=35\nenabled=0\n").unwrap();
        assert!(!config.enabled);
        assert!(
            !ResilienceConfig::from_config_text("enabled=false")
                .unwrap()
                .enabled
        );
        assert!(
            !ResilienceConfig::from_config_text("enabled=off")
                .unwrap()
                .enabled
        );
    }

    #[test]
    fn missing_config_file_is_disabled() {
        let path = std::env::temp_dir().join("owrt-resilience-test-definitely-missing.conf");
        let _ = std::fs::remove_file(&path);
        let config = ResilienceConfig::load_from_env_or_file(None, &path).unwrap();
        assert!(!config.enabled);
    }

    #[test]
    fn environment_overrides_config_file() {
        let mut path = std::env::temp_dir();
        path.push(format!(
            "owrt-resilience-test-{}-{}.conf",
            std::process::id(),
            1
        ));
        std::fs::write(&path, "hedge_delay_ms=20\n").unwrap();
        let config =
            ResilienceConfig::load_from_env_or_file(Some("hedge_delay_ms=70"), &path).unwrap();
        assert_eq!(config.hedge_delay_ms, 70);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn invalid_config_file_syntax_is_error() {
        assert!(ResilienceConfig::from_config_text("hedge_delay_ms=nope").is_err());
        assert!(ResilienceConfig::from_config_text("unknown_key=1").is_err());
        assert!(ResilienceConfig::from_config_text("enabled=maybe").is_err());
        assert!(!ResilienceConfig::from_config_text("").unwrap().enabled);
        assert!(
            !ResilienceConfig::from_config_text("# comment only")
                .unwrap()
                .enabled
        );
        assert!(
            ResilienceConfig::from_config_text("enabled=1")
                .unwrap()
                .enabled
        );
        assert!(
            !ResilienceConfig::from_config_text("enabled=1\nenabled=0")
                .unwrap()
                .enabled
        );
    }

    #[test]
    fn hedged_outpaced_only_updates_rtt_not_failure_state() {
        let mut tracker = UpstreamHealthTracker::new(ResilienceConfig::recommended());
        tracker.record_udp_hedged_outpaced(v4(1), 80);
        tracker.record_udp_hedged_outpaced(v4(1), 120);
        let health = tracker.udp_snapshot(v4(1), 200).unwrap();
        assert_eq!(health.consecutive_failures, 0);
        assert!(!health.circuit_open);
        assert_eq!(health.success_rate_permille, 1000);
        assert!(health.ewma_rtt_ms.unwrap() >= 100);
    }
}
