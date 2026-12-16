use std::io::{self, Error};

const CASE: &str = "\tcase \"$sendclientid\" in\n";
const END: &str = "\n\tesac\n";

pub(super) fn patch(source: &str, version: &str) -> io::Result<String> {
    let helper = match version {
        "v4" => "proto_dhcp_get_default_clientid",
        "v6" => "proto_dhcpv6_get_default_duid",
        _ => return Err(Error::other("unknown DHCP provider version")),
    };
    if source.matches(CASE).count() != 1 || source.matches(helper).count() != 3 {
        return Err(Error::other("unexpected DHCP identity source"));
    }
    let (before, helper_body) = source
        .split_once(&format!("{helper}() {{\n"))
        .ok_or_else(|| Error::other("missing DHCP identity helper"))?;
    let (_, after_helper) = helper_body
        .split_once("\n}\n\n")
        .ok_or_else(|| Error::other("missing end of DHCP identity helper"))?;
    let (before_case, case_body) = after_helper
        .split_once(CASE)
        .ok_or_else(|| Error::other("missing DHCP identity mode case"))?;
    let (_, after_case) = case_body
        .split_once(END)
        .ok_or_else(|| Error::other("missing end of DHCP identity mode case"))?;
    Ok(format!(
        r#"{before}{before_case}	clientid=$(/usr/libexec/owrt-init --dhcp-select-id {version} "$iface" "${{sendclientid-}}" "${{clientid-}}")
{after_case}"#
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leaves_flag_assembly_and_launch_wrapper_unchanged() {
        for (version, helper, flag) in [
            ("v4", "proto_dhcp_get_default_clientid", "v4-options"),
            ("v6", "proto_dhcpv6_get_default_duid", "v6-options"),
        ] {
            let input = format!(
                "head\n{helper}() {{\n\tlegacy\n}}\n\nother\n{CASE}{helper}\n{helper}{END}{flag}\nproto_run_command\n"
            );
            let cooked = patch(&input, version).unwrap();
            assert!(cooked.starts_with("head\nother\n"));
            assert!(cooked.ends_with(&format!("{flag}\nproto_run_command\n")));
            assert!(cooked.contains(&format!("--dhcp-select-id {version}")));
            assert!(!cooked.contains(helper));
            assert!(patch(&format!("{input}{input}"), version).is_err());
        }
    }
}
