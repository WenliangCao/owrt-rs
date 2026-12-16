use std::io::{self, Error};

const ORIGINAL: &str = r#"	[ -n "$vendorid" ] && append dhcpopts "-x 0x3c:$(echo -n "$vendorid" | hexdump -ve '1/1 "%02x"')""#;
const NATIVE: &str = r#"	local vendor_plan vendor_payload emptyvendorid=
	vendor_plan=$(/usr/libexec/owrt-init --dhcpv4-vendor "${vendorid-}" "${dhcpopts-}") || return
	case "$vendor_plan" in 1:*) emptyvendorid=1 ;; esac
	vendor_payload=${vendor_plan#*:}
	[ -n "$vendor_payload" ] && append dhcpopts "-x 0x3c:$vendor_payload""#;
const OLD_START: &str = "\t# Avoid sending duplicate Option 60 values\n";
const OLD_END: &str = "\n\tproto_export \"INTERFACE=$config\"\n";

pub(super) fn patch(source: &str) -> io::Result<String> {
    if source.matches(ORIGINAL).count() != 1
        || source.matches(OLD_START).count() != 1
        || source.matches(OLD_END).count() != 1
    {
        return Err(Error::other("unexpected DHCPv4 vendor option assembly"));
    }
    let (before, tail) = source
        .split_once(OLD_START)
        .ok_or_else(|| Error::other("missing vendor suppression anchor"))?;
    let (_, after) = tail
        .split_once(OLD_END)
        .ok_or_else(|| Error::other("missing DHCPv4 export anchor"))?;
    Ok([&before.replacen(ORIGINAL, NATIVE, 1), OLD_END, after].concat())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_placement_before_implicit_requests_and_final_argv() {
        let source = format!("head\n{ORIGINAL}\nimplicit\n{OLD_START}old glob\n{OLD_END}tail\n");
        assert_eq!(
            patch(&source).unwrap(),
            format!("head\n{NATIVE}\nimplicit\n{OLD_END}tail\n")
        );
        assert!(patch(&format!("{source}{source}")).is_err());
    }
}
