use std::error::Error;
use std::fmt;
use std::path::{Path, PathBuf};

pub const DEFAULT_OFFLOAD_POLICY_PATH: &str = "/etc/owrt-fw4-offload.conf";
pub const CONNTRACK_ACCT_SYSCTL_PATH: &str = "/proc/sys/net/netfilter/nf_conntrack_acct";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WmmClass {
    #[default]
    None,
    Vi,
    Vo,
}

impl WmmClass {
    pub fn nft_priority(self) -> Option<&'static str> {
        match self {
            Self::None => None,
            Self::Vi => Some("0:105"),
            Self::Vo => Some("0:106"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OffloadPolicy {
    pub enabled: bool,
    pub min_bytes: u64,
    pub wmm_max_bytes: u64,
    pub exclude_ports: Vec<u16>,
    pub mice_wmm: WmmClass,
    pub local_syn_wmm: WmmClass,
}

impl OffloadPolicy {
    pub fn disabled() -> Self {
        Self::default()
    }

    pub fn validate(&self) -> Result<(), OffloadPolicyError> {
        if self.min_bytes != 0 && !(1024..=104_857_600).contains(&self.min_bytes) {
            return Err(OffloadPolicyError::new(
                "min_bytes must be 0 or in 1024..=104857600",
            ));
        }
        if self.wmm_max_bytes != 0 && !(256..=65_536).contains(&self.wmm_max_bytes) {
            return Err(OffloadPolicyError::new(
                "wmm_max_bytes must be 0 or in 256..=65536",
            ));
        }
        if self.exclude_ports.len() > 16 {
            return Err(OffloadPolicyError::new("at most 16 exclude ports"));
        }
        if self.exclude_ports.contains(&0) {
            return Err(OffloadPolicyError::new("exclude ports must be nonzero"));
        }
        Ok(())
    }

    pub fn from_config_text(text: &str) -> Result<Self, OffloadPolicyError> {
        let mut policy = Self::disabled();
        let mut explicit_enabled = None;
        let mut saw_wmm_max_bytes = false;
        for entry in entries(text) {
            let Some((key, value)) = entry.split_once('=') else {
                return Err(OffloadPolicyError::new(format!(
                    "invalid setting {entry:?}"
                )));
            };
            let key = key.trim();
            let value = value.trim();
            match key {
                "enabled" => {
                    let enabled = parse_bool(value)
                        .ok_or_else(|| OffloadPolicyError::new("enabled must be boolean"))?;
                    explicit_enabled = Some(enabled && explicit_enabled != Some(false));
                }
                "min_bytes" => {
                    policy.min_bytes = parse_number(key, value)?;
                }
                "wmm_max_bytes" => {
                    policy.wmm_max_bytes = parse_number(key, value)?;
                    saw_wmm_max_bytes = true;
                }
                "exclude_port" => {
                    policy.exclude_ports.push(parse_port(value)?);
                }
                "exclude_ports" => {
                    for part in
                        value.split(|c: char| c == ',' || c == '+' || c.is_ascii_whitespace())
                    {
                        if !part.is_empty() {
                            policy.exclude_ports.push(parse_port(part)?);
                        }
                    }
                }
                "mice_wmm" => policy.mice_wmm = parse_wmm(value)?,
                "local_syn_wmm" => policy.local_syn_wmm = parse_wmm(value)?,
                _ => {
                    return Err(OffloadPolicyError::new(format!(
                        "unknown offload policy key {key:?}"
                    )));
                }
            }
        }
        policy.exclude_ports.sort_unstable();
        policy.exclude_ports.dedup();
        if !saw_wmm_max_bytes && policy.mice_wmm != WmmClass::None {
            policy.wmm_max_bytes = 16_384;
        }
        policy.validate()?;
        policy.enabled = explicit_enabled.unwrap_or(false);
        Ok(policy)
    }

    pub fn uses_ct_bytes(&self) -> bool {
        self.enabled
            && (self.min_bytes > 0 || (self.mice_wmm != WmmClass::None && self.wmm_max_bytes > 0))
    }

    pub fn enforce_conntrack_acct(&mut self, sysctl_path: &Path) -> Result<(), OffloadPolicyError> {
        if self.uses_ct_bytes() && !conntrack_acct_enabled(sysctl_path) {
            *self = Self::disabled();
            return Err(OffloadPolicyError::new(
                "net.netfilter.nf_conntrack_acct is not 1; refusing ct bytes rules so traffic cannot silently bypass flow offload",
            ));
        }
        Ok(())
    }

    pub fn load_from_env_or_file(
        env_value: Option<&str>,
        path: &Path,
    ) -> Result<Self, OffloadPolicyError> {
        if let Some(value) = env_value {
            return Self::from_config_text(value);
        }
        match std::fs::read_to_string(path) {
            Ok(text) => Self::from_config_text(&text),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::disabled()),
            Err(error) => Err(OffloadPolicyError::new(format!(
                "cannot read {}: {error}",
                path.display()
            ))),
        }
    }

    pub fn policy_path() -> PathBuf {
        std::env::var_os("OWRT_FW4_OFFLOAD_POLICY_FILE")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(DEFAULT_OFFLOAD_POLICY_PATH))
    }
}

pub fn conntrack_acct_enabled(path: &Path) -> bool {
    std::fs::read_to_string(path)
        .map(|text| text.trim() == "1")
        .unwrap_or(false)
}

fn entries(text: &str) -> Vec<String> {
    let mut result: Vec<String> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut line_entries: Vec<String> = Vec::new();
        for token in line.split([',', ';']) {
            let token = token.trim();
            if token.is_empty() {
                continue;
            }
            if token.contains('=') || line_entries.is_empty() {
                line_entries.push(token.to_owned());
            } else if let Some(last) = line_entries.last_mut() {
                last.push(',');
                last.push_str(token);
            }
        }
        result.extend(line_entries);
    }
    result
}

fn parse_bool(value: &str) -> Option<bool> {
    match value {
        "1" | "true" | "on" | "yes" => Some(true),
        "0" | "false" | "off" | "no" => Some(false),
        _ => None,
    }
}

fn parse_number(key: &str, value: &str) -> Result<u64, OffloadPolicyError> {
    value
        .parse()
        .map_err(|_| OffloadPolicyError::new(format!("invalid numeric value for {key}")))
}

fn parse_port(value: &str) -> Result<u16, OffloadPolicyError> {
    let port = value
        .parse::<u16>()
        .map_err(|_| OffloadPolicyError::new("invalid exclude port"))?;
    if port == 0 {
        return Err(OffloadPolicyError::new("exclude ports must be nonzero"));
    }
    Ok(port)
}

fn parse_wmm(value: &str) -> Result<WmmClass, OffloadPolicyError> {
    match value {
        "none" | "0" | "off" => Ok(WmmClass::None),
        "vi" | "ac_vi" => Ok(WmmClass::Vi),
        "vo" | "ac_vo" => Ok(WmmClass::Vo),
        _ => Err(OffloadPolicyError::new("WMM class must be none, vi, or vo")),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OffloadPolicyError {
    message: String,
}

impl OffloadPolicyError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for OffloadPolicyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}
impl Error for OffloadPolicyError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_multiline_file_comments_and_ports() {
        let policy = OffloadPolicy::from_config_text(
            "# comment\nenabled=1\nmin_bytes=65536\nexclude_ports=53,123\nexclude_port=853\nmice_wmm=vi\nlocal_syn_wmm=vo\n",
        )
        .unwrap();
        assert!(policy.enabled);
        assert_eq!(policy.min_bytes, 65536);
        assert_eq!(policy.exclude_ports, vec![53, 123, 853]);
        assert_eq!(policy.mice_wmm, WmmClass::Vi);
        assert_eq!(policy.local_syn_wmm, WmmClass::Vo);
    }

    #[test]
    fn parses_single_line_env_unambiguously() {
        let policy = OffloadPolicy::from_config_text(
            "enabled=1;min_bytes=1024;exclude_ports=53,123;mice_wmm=vo",
        )
        .unwrap();
        assert_eq!(policy.exclude_ports, vec![53, 123]);
        assert_eq!(policy.mice_wmm, WmmClass::Vo);
        let plus = OffloadPolicy::from_config_text("enabled=1;exclude_ports=53+123").unwrap();
        assert_eq!(plus.exclude_ports, vec![53, 123]);
        assert!(OffloadPolicy::from_config_text("exclude_ports=53\n80").is_err());
        let policy = OffloadPolicy::from_config_text(
            "enabled=1,exclude_port=53,exclude_port=123,min_bytes=1024",
        )
        .unwrap();
        assert_eq!(policy.exclude_ports, vec![53, 123]);
    }

    #[test]
    fn validates_ranges_and_disabled_file() {
        assert!(!OffloadPolicy::from_config_text("").unwrap().enabled);
        assert!(
            !OffloadPolicy::from_config_text("enabled=0\nmin_bytes=1024")
                .unwrap()
                .enabled
        );
        assert!(
            !OffloadPolicy::from_config_text("min_bytes=262144")
                .unwrap()
                .enabled
        );
        assert!(OffloadPolicy::from_config_text("min_bytes=1023").is_err());
        assert!(OffloadPolicy::from_config_text("enabled=1\nwmm_max_bytes=65537").is_err());
        assert!(OffloadPolicy::from_config_text("exclude_port=0").is_err());
        assert!(OffloadPolicy::from_config_text("unknown=1").is_err());
    }

    #[test]
    fn missing_file_is_disabled_and_env_overrides() {
        let path =
            std::env::temp_dir().join(format!("owrt-fw4-policy-missing-{}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        assert!(
            !OffloadPolicy::load_from_env_or_file(None, &path)
                .unwrap()
                .enabled
        );
        let file = std::env::temp_dir().join(format!("owrt-fw4-policy-{}", std::process::id()));
        std::fs::write(&file, "enabled=1\nmin_bytes=1024\n").unwrap();
        let policy = OffloadPolicy::load_from_env_or_file(Some("enabled=0"), &file).unwrap();
        assert!(!policy.enabled);
        let policy = OffloadPolicy::load_from_env_or_file(None, &file).unwrap();
        assert!(policy.enabled);
        let _ = std::fs::remove_file(file);
    }

    #[test]
    fn conntrack_acct_guard_rejects_zero_and_missing() {
        let base = std::env::temp_dir().join(format!("owrt-fw4-acct-{}", std::process::id()));
        std::fs::write(&base, "0\n").unwrap();
        let mut policy = OffloadPolicy::from_config_text("enabled=1\nmin_bytes=65536").unwrap();
        assert!(policy.enforce_conntrack_acct(&base).is_err());
        assert!(!policy.enabled);
        std::fs::write(&base, "1\n").unwrap();
        let mut policy = OffloadPolicy::from_config_text("enabled=1\nmin_bytes=65536").unwrap();
        assert!(policy.enforce_conntrack_acct(&base).is_ok());
        assert!(policy.enabled);
        let mut policy = OffloadPolicy::from_config_text("enabled=1\nmin_bytes=65536").unwrap();
        assert!(policy
            .enforce_conntrack_acct(&base.with_file_name("missing-owrt-acct"))
            .is_err());
        let _ = std::fs::remove_file(base);
    }

    #[test]
    fn wmm_priorities_are_linux_up_classes() {
        assert_eq!(WmmClass::Vi.nft_priority(), Some("0:105"));
        assert_eq!(WmmClass::Vo.nft_priority(), Some("0:106"));
        assert_eq!(WmmClass::None.nft_priority(), None);
    }
}
