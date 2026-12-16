//! Keep one shared cache in the existing Shell ABI while moving extraction
//! and output encoding for the fixed l3_device query to Rust.
use std::io::{self, Error};

const OPEN: &str = "__network_ifstatus() {\n\tlocal __tmp\n\n";
const AFTER_CACHE: &str = "\n\n\t__tmp=\"$(jsonfilter ";
const ORIGINAL: &str = r#"network_get_device() { __network_ifstatus "$1" "$2" ".l3_device"; }"#;
const NATIVE: &str = r#"network_get_device() {
	local __device
	__network_load_cache
	# Keep trailing newlines and distinguish an empty value from no value.
	__device=$( __NETWORK_CACHE="${__NETWORK_CACHE-}" /usr/libexec/owrt-init --network-device-query "$2" && printf . ) || {
		unset "$1"
		return 1
	}
	export "$1=${__device%.}"
}"#;

pub(super) fn patch(original: &str) -> io::Result<String> {
    if original.matches(OPEN).count() != 1
        || original.matches(AFTER_CACHE).count() != 1
        || original.matches(ORIGINAL).count() != 1
    {
        return Err(Error::other("unexpected network.sh device query"));
    }
    let (before, tail) = original.split_once(OPEN).unwrap();
    let (cache, after) = tail.split_once(AFTER_CACHE).unwrap();
    let shell = format!(
        "{before}__network_load_cache() {{\n\tlocal __tmp\n\n{cache}\n\treturn 0\n}}\n\n{OPEN}\t__network_load_cache{AFTER_CACHE}{after}"
    );
    Ok(shell.replacen(ORIGINAL, NATIVE, 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_is_shared_without_changing_legacy_fetch_or_other_queries() {
        let cache = "\t# fetch once";
        let input = format!("before\n{OPEN}{cache}{AFTER_CACHE}old)\n}}\n{ORIGINAL}\nafter\n");
        let output = patch(&input).unwrap();
        assert_eq!(output.matches(cache).count(), 1);
        assert!(output.contains(&format!("{OPEN}\t__network_load_cache{AFTER_CACHE}old)")));
        assert!(output.contains(NATIVE));
        assert!(output.starts_with("before\n"));
        assert!(output.ends_with("after\n"));
        assert!(patch(&format!("{input}{input}")).is_err());
        assert!(patch("missing").is_err());
    }
}
