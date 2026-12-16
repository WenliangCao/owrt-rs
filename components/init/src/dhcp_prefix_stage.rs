use std::io::{self, Error};

const START: &str = "\t[ -z \"$reqprefix\" -o \"$reqprefix\" = \"auto\" ] && reqprefix=0\n";
const END: &str = "\t\tappend opts \"-P$reqprefix\"\n\t}\n";
const NATIVE: &str = r#"	reqprefix=$(/usr/libexec/owrt-init --dhcpv6-prefix-hint "$iface" "${reqprefix-}")
	[ -n "$reqprefix" ] && append opts "-P$reqprefix"
"#;

pub(super) fn patch(source: &str) -> io::Result<String> {
    if source.matches(START).count() != 1 || source.matches(END).count() != 1 {
        return Err(Error::other("unexpected DHCPv6 prefix hint assembly"));
    }
    let (before, tail) = source
        .split_once(START)
        .ok_or_else(|| Error::other("missing prefix hint start"))?;
    let (_, after) = tail
        .split_once(END)
        .ok_or_else(|| Error::other("missing prefix hint end"))?;
    Ok([before, NATIVE, after].concat())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leaves_other_options_and_process_dispatch_unchanged() {
        let original = format!("before\n{START}old hint\n{END}after\nproto_run_command\n");
        assert_eq!(
            patch(&original).unwrap(),
            format!("before\n{NATIVE}after\nproto_run_command\n")
        );
        assert!(patch(&format!("{original}{original}")).is_err());
    }
}
