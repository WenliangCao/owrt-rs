//! Keep protocol-specific wrappers and the existing unnumbered dependency/cache boundary.
use std::io;

const START: &str = "ppp_generic_setup() {\n";
const END: &str = "\n}\n\nppp_generic_teardown() {\n";
const UNNUMBERED: &str = "\t[ -n \"$unnumbered\" ] && {\n";
const OPTIONS: &str = "\n\n\t[ -n \"$keepalive\" ]";

pub(super) fn patch(source: &str) -> io::Result<String> {
    let unexpected = || io::Error::other("unexpected PPP setup provider");
    if source.matches(START).count() != 1 || source.matches(END).count() != 1 {
        return Err(unexpected());
    }
    let (head, setup) = source.split_once(START).ok_or_else(unexpected)?;
    let (setup, tail) = setup.split_once(END).ok_or_else(unexpected)?;
    let (_, unnumbered) = setup.split_once(UNNUMBERED).ok_or_else(unexpected)?;
    let (unnumbered, _) = unnumbered.split_once(OPTIONS).ok_or_else(unexpected)?;
    if !unnumbered.contains("--ppp-unnumbered-ip")
        || !unnumbered.contains("proto_block_restart")
        || setup.matches("proto_run_command").count() != 1
    {
        return Err(unexpected());
    }
    Ok([
        head,
        START,
        r#"	local config="$1"; shift
	local localip unnumbered
	json_get_var unnumbered unnumbered
"#,
        UNNUMBERED,
        unnumbered,
        r#"
	printf '%s' "${data-}" | /usr/libexec/owrt-init --ppp-setup "$config" "${proto-}" "$localip" \
		"${autoipv6-}" "${mtu-}" "${connect-}" "${disconnect-}" "$@""#,
        END,
        tail,
    ]
    .concat())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_unnumbered_order_and_other_provider_functions() {
        let pre = "# unrelated\n";
        let post = "\ttrue\n}\n\nproto_ppp_setup() {\n\ttrue\n}\n";
        let flow = "\t\t( proto_add_host_dependency \"$config\" \"\" \"$unnumbered\" )\n\t\t__network_load_cache\n\t\tlocalip=$( /usr/libexec/owrt-init --ppp-unnumbered-ip \"$unnumbered\" )\n\t\t[ -n \"$localip\" ] || { proto_block_restart \"$config\"; return; }\n\t}";
        let input = format!(
            "{pre}{START}\told\n{UNNUMBERED}{flow}{OPTIONS} || true\n\tproto_run_command\n{END}{post}"
        );
        let result = patch(&input).unwrap();
        assert!(result.starts_with(pre));
        assert!(result.ends_with(&format!("{END}{post}")));
        let flow_end = result.find(flow).unwrap() + flow.len();
        assert!(result[flow_end..].contains("--ppp-setup \"$config\""));
        assert!(!result.contains("proto_run_command"));
        assert!(patch(&input.replace("--ppp-unnumbered-ip", "--unexpected")).is_err());
        assert!(patch(&format!("{input}{input}")).is_err());
    }
}
