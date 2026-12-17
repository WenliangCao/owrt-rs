//! Preserve the legacy shell interpreter inside the optional dnsmasq jail.
use std::io::{self, Error};

const DNSMASQ_DEPS: &str =
    "DHCPSCRIPT_DEPENDS=\"/usr/share/libubox/jshn.sh /usr/bin/jshn /bin/ubus /usr/bin/env\"";

pub(super) fn dnsmasq_shell_dependency(original: &str) -> io::Result<String> {
    if original
        .lines()
        .filter(|line| *line == DNSMASQ_DEPS)
        .count()
        != 1
    {
        return Err(Error::other(
            "unexpected dnsmasq jail dependency declaration",
        ));
    }
    Ok(original.replacen(
        DNSMASQ_DEPS,
        &format!("{} /bin/sh\"", DNSMASQ_DEPS.trim_end_matches('"')),
        1,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_pinned_jail_declaration_gains_the_shell_path() {
        let input = format!("#!/bin/sh\n{DNSMASQ_DEPS}\nexit 0\n");
        let output = dnsmasq_shell_dependency(&input).unwrap();
        assert_eq!(output.replace(" /bin/sh\"\n", "\"\n"), input);
        assert!(dnsmasq_shell_dependency("unknown").is_err());
        assert!(dnsmasq_shell_dependency(&format!("{input}{DNSMASQ_DEPS}\n")).is_err());
    }
}
