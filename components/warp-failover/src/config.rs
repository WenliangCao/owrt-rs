use std::env;
use std::fmt;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::path::PathBuf;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub dev: String,
    pub table: u32,
    pub priority: u32,
    pub lan_iface: String,
    pub wg_conf: PathBuf,
    pub addr_file: PathBuf,
    pub force_file: PathBuf,
    pub targets: Vec<SocketAddrV4>,
    pub normal_interval: Duration,
    pub suspect_interval: Duration,
    pub warp_interval: Duration,
    pub probe_timeout: Duration,
    pub bad_max_reachable: usize,
    pub good_min_reachable: usize,
    pub bad_rounds: u32,
    pub good_rounds: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigError(String);

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for ConfigError {}

impl Default for Config {
    fn default() -> Self {
        Self {
            dev: "warp".to_string(),
            table: 100,
            priority: 1000,
            lan_iface: "br-lan".to_string(),
            wg_conf: PathBuf::from("/etc/warp/wg.conf"),
            addr_file: PathBuf::from("/etc/warp/address4"),
            force_file: PathBuf::from("/tmp/warp-failover.force"),
            targets: [
                SocketAddrV4::new(Ipv4Addr::new(1, 1, 1, 1), 80),
                SocketAddrV4::new(Ipv4Addr::new(142, 250, 185, 68), 80),
                SocketAddrV4::new(Ipv4Addr::new(17, 253, 144, 10), 80),
                SocketAddrV4::new(Ipv4Addr::new(151, 101, 1, 140), 80),
            ]
            .to_vec(),
            normal_interval: Duration::from_secs(5),
            suspect_interval: Duration::from_millis(300),
            warp_interval: Duration::from_secs(5),
            probe_timeout: Duration::from_millis(1400),
            bad_max_reachable: 2,
            good_min_reachable: 3,
            bad_rounds: 3,
            good_rounds: 12,
        }
    }
}

impl Config {
    pub fn from_env() -> Result<Self, ConfigError> {
        let mut config = Self::default();
        if let Some(value) = env::var_os("WARP_FAILOVER_TARGETS") {
            let text = value.to_string_lossy();
            let mut targets = Vec::new();
            for item in text.split(|c: char| c == ',' || c.is_ascii_whitespace()) {
                if item.is_empty() {
                    continue;
                }
                let target = if let Ok(addr) = item.parse::<SocketAddrV4>() {
                    addr
                } else if let Ok(ip) = item.parse::<Ipv4Addr>() {
                    SocketAddrV4::new(ip, 80)
                } else {
                    return Err(ConfigError(format!("invalid target {item:?}")));
                };
                targets.push(target);
            }
            if targets.is_empty() {
                return Err(ConfigError("WARP_FAILOVER_TARGETS is empty".into()));
            }
            config.targets = targets;
        }
        if let Some(value) = env::var_os("WARP_FAILOVER_FORCE_FILE") {
            if value.is_empty() {
                return Err(ConfigError("WARP_FAILOVER_FORCE_FILE is empty".into()));
            }
            config.force_file = PathBuf::from(value);
        }
        config.normal_interval = duration_env("WARP_FAILOVER_NORMAL_MS", config.normal_interval)?;
        config.suspect_interval =
            duration_env("WARP_FAILOVER_SUSPECT_MS", config.suspect_interval)?;
        config.probe_timeout = duration_env("WARP_FAILOVER_TIMEOUT_MS", config.probe_timeout)?;
        config.bad_rounds = rounds_env("WARP_FAILOVER_BAD_ROUNDS", config.bad_rounds)?;
        config.good_rounds = rounds_env("WARP_FAILOVER_GOOD_ROUNDS", config.good_rounds)?;
        config.validate()?;
        Ok(config)
    }

    pub fn validate(&self) -> Result<(), ConfigError> {
        if self.dev.is_empty() || self.lan_iface.is_empty() {
            return Err(ConfigError(
                "device and LAN interface names are required".into(),
            ));
        }
        if self.targets.is_empty() {
            return Err(ConfigError("at least one probe target is required".into()));
        }
        if self.normal_interval.is_zero()
            || self.suspect_interval.is_zero()
            || self.warp_interval.is_zero()
            || self.probe_timeout.is_zero()
        {
            return Err(ConfigError(
                "intervals and probe timeout must be nonzero".into(),
            ));
        }
        if self.bad_max_reachable >= self.targets.len()
            || self.good_min_reachable > self.targets.len()
            || self.good_min_reachable <= self.bad_max_reachable
        {
            return Err(ConfigError(
                "probe thresholds must satisfy bad_max < good_min <= target count".into(),
            ));
        }
        if self.bad_rounds == 0 || self.good_rounds == 0 {
            return Err(ConfigError("round counts must be nonzero".into()));
        }
        Ok(())
    }
}

fn duration_env(name: &str, default: Duration) -> Result<Duration, ConfigError> {
    match env::var(name) {
        Ok(value) => {
            let ms = value
                .parse::<u64>()
                .map_err(|_| ConfigError(format!("{name} must be a positive millisecond count")))?;
            if ms == 0 || ms > 3_600_000 {
                return Err(ConfigError(format!("{name} out of range")));
            }
            Ok(Duration::from_millis(ms))
        }
        Err(env::VarError::NotPresent) => Ok(default),
        Err(env::VarError::NotUnicode(_)) => Err(ConfigError(format!("{name} is not UTF-8"))),
    }
}

fn rounds_env(name: &str, default: u32) -> Result<u32, ConfigError> {
    match env::var(name) {
        Ok(value) => {
            let rounds = value
                .parse::<u32>()
                .map_err(|_| ConfigError(format!("{name} must be a positive integer")))?;
            if rounds == 0 || rounds > 10_000 {
                return Err(ConfigError(format!("{name} out of range")));
            }
            Ok(rounds)
        }
        Err(env::VarError::NotPresent) => Ok(default),
        Err(env::VarError::NotUnicode(_)) => Err(ConfigError(format!("{name} is not UTF-8"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_shell_contract_with_adaptive_timing() {
        let config = Config::default();
        assert_eq!(config.dev, "warp");
        assert_eq!(config.table, 100);
        assert_eq!(config.priority, 1000);
        assert_eq!(config.targets.len(), 4);
        assert_eq!(config.normal_interval, Duration::from_secs(5));
        assert_eq!(config.suspect_interval, Duration::from_millis(300));
        assert_eq!(config.probe_timeout, Duration::from_millis(1400));
        assert!(config.validate().is_ok());
    }
}
