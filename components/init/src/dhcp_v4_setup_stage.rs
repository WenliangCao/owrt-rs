use std::io::{self, Error};

const START: &str = "proto_dhcp_add_sendopts() {\n";
const RENEW: &str = "proto_dhcp_renew() {\n";
const NATIVE: &str = r#"proto_dhcp_setup() {
	/usr/libexec/owrt-init --dhcpv4-setup "$1" "$2" "${data-}"
}

"#;

pub(super) fn patch(source: &str) -> io::Result<String> {
    if source.matches(START).count() != 1
        || source.matches("proto_dhcp_setup() {\n").count() != 1
        || source.matches(RENEW).count() != 1
    {
        return Err(Error::other("unexpected DHCPv4 provider source"));
    }
    let (before, tail) = source
        .split_once(START)
        .ok_or_else(|| Error::other("missing DHCPv4 setup helpers"))?;
    let (_, after) = tail
        .split_once(RENEW)
        .ok_or_else(|| Error::other("missing DHCPv4 renewal boundary"))?;
    Ok([before, NATIVE, RENEW, after].concat())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keeps_registration_and_lifecycle_outside_setup() {
        let input = format!(
            "register\n{START}helpers\nproto_dhcp_setup() {{\nold\n}}\n{RENEW}renew and end\n"
        );
        assert_eq!(
            patch(&input).unwrap(),
            format!("register\n{NATIVE}{RENEW}renew and end\n")
        );
        assert!(patch(&format!("{input}{input}")).is_err());
    }
}
