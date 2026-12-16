//! Rewrite only the pinned unnumbered address selection in staged PPP.
use std::io::{self, Error};

const HELPER: &str = "ppp_select_ipaddr()\n{\n";
const BEFORE: &str = r#"		local subnets
		( proto_add_host_dependency "$config" "" "$unnumbered" )
		network_get_subnets subnets "$unnumbered"
		localip=$(ppp_select_ipaddr "$subnets")"#;
const AFTER: &str = r#"		( proto_add_host_dependency "$config" "" "$unnumbered" )
		__network_load_cache
		localip=$( __NETWORK_CACHE="${__NETWORK_CACHE-}" /usr/libexec/owrt-init --ppp-unnumbered-ip "$unnumbered" ) || localip="#;

pub(super) fn patch(source: &str) -> io::Result<String> {
    if source.matches("ppp_select_ipaddr").count() != 2 || source.matches(BEFORE).count() != 1 {
        return Err(Error::other("unexpected PPP address-selection source"));
    }
    let (head, after_helper_start) = source
        .split_once(HELPER)
        .ok_or_else(|| Error::other("missing PPP address selector"))?;
    let (_, tail) = after_helper_start
        .split_once("\n}\n\n")
        .ok_or_else(|| Error::other("missing end of PPP address selector"))?;
    let mut patched = String::with_capacity(source.len());
    patched.push_str(head);
    patched.push_str(&tail.replacen(BEFORE, AFTER, 1));
    Ok(patched)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserve_dependency_then_selection_then_restart_guard() {
        let input = format!(
            "head\n{HELPER}\techo original\n}}\n\nother\n{BEFORE}\n\t\tproto_block_restart\ntail\n"
        );
        let output = patch(&input).unwrap();
        assert_eq!(
            output,
            format!("head\nother\n{AFTER}\n\t\tproto_block_restart\ntail\n")
        );
        assert!(patch(&format!("{input}{input}")).is_err());
        assert!(patch("missing").is_err());
    }
}
