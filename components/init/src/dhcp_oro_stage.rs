use std::io::{self, Error};

const START: &str = "\t# Dynamically add OROs to support loaded packages.\n";
const END: &str = "\tappend opts \"-t${soltimeout:-120}\"\n";
const NATIVE: &str = r#"	local request_options
	request_options=$(/usr/libexec/owrt-init --dhcpv6-oro "${reqopts-}") || return
	append opts "$request_options"

"#;

pub(super) fn patch(source: &str) -> io::Result<String> {
    if source.matches(START).count() != 1 || source.matches(END).count() != 1 {
        return Err(Error::other("unexpected DHCPv6 request-option assembly"));
    }
    let (before, tail) = source
        .split_once(START)
        .ok_or_else(|| Error::other("missing request-option start"))?;
    let (_, after) = tail
        .split_once(END)
        .ok_or_else(|| Error::other("missing request-option end"))?;
    Ok([before, NATIVE, END, after].concat())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn leaves_timeout_and_other_launch_options_unchanged() {
        let original = format!("before\n{START}old\n{END}after\n");
        assert_eq!(
            patch(&original).unwrap(),
            format!("before\n{NATIVE}{END}after\n")
        );
        assert!(patch(&format!("{original}{original}")).is_err());
    }
}
