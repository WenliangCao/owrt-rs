use std::io::{self, Error};

pub(super) fn patch(source: &str, provider: &str) -> io::Result<String> {
    let mut cooked = source.to_owned();
    for (job, mode) in [("renew", "renew"), ("teardown", "stop")] {
        let start = format!("proto_{provider}_{job}() {{\n");
        if cooked.matches(&start).count() != 1 {
            return Err(Error::other(format!("unexpected {provider} {job} source")));
        }
        let (before, tail) = cooked
            .split_once(&start)
            .ok_or_else(|| Error::other("missing lifecycle entry"))?;
        let (_, after) = tail
            .split_once("\n}\n")
            .ok_or_else(|| Error::other("missing lifecycle entry end"))?;
        cooked = format!(
            r#"{before}{start}	/usr/libexec/owrt-init --dhcp-lifecycle {mode} "$1"
}}
{after}"#
        );
    }
    Ok(cooked)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replaces_exact_renew_and_teardown_only() {
        for name in ["dhcp", "dhcpv6"] {
            let source = format!(
                "before\nproto_{name}_renew() {{\nrenew old\n}}\nmid\nproto_{name}_teardown() {{\nstop old\n}}\nafter\n"
            );
            let cooked = patch(&source, name).unwrap();
            assert!(cooked.starts_with("before\n"));
            assert!(cooked.contains("--dhcp-lifecycle renew"));
            assert!(cooked.contains("\nmid\n"));
            assert!(cooked.contains("--dhcp-lifecycle stop"));
            assert!(cooked.ends_with("after\n"));
            assert!(!cooked.contains(" old"));
            assert!(patch(&format!("{source}{source}"), name).is_err());
        }
    }
}
