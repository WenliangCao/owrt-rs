//! Keep one shared cache in the existing Shell ABI while moving extraction
//! and output encoding for fixed snapshot fields to Rust.
use std::io::{self, Error};

const OPEN: &str = "__network_ifstatus() {\n\tlocal __tmp\n\n";
const AFTER_CACHE: &str = "\n\n\t__tmp=\"$(jsonfilter ";
const QUERIES: [(&str, &str); 9] = [
    ("network_get_device", "l3_device"),
    ("network_get_physdev", "device"),
    ("network_get_protocol", "proto"),
    ("network_get_uptime", "uptime"),
    ("network_get_metric", "metric"),
    ("network_get_ipaddr", "ipv4-address"),
    ("network_get_subnet", "ipv4-subnet"),
    ("network_get_ipaddrs", "ipv4-addresses"),
    ("network_get_subnets", "ipv4-subnets"),
];
const UP_ORIGINAL: &str = r#"network_is_up()
{
	local __up
	__network_ifstatus "__up" "$1" ".up" && [ "$__up" = 1 ]
}"#;
const UP_NATIVE: &str = r#"network_is_up()
{
	local __up
	__network_read_field "__up" "$1" "up" && [ "$__up" = 1 ]
}"#;
const NATIVE: &str = r#"__network_read_field() {
	local __network_field_result
	__network_load_cache
	# Keep trailing newlines and distinguish an empty value from no value.
	__network_field_result=$( __NETWORK_CACHE="${__NETWORK_CACHE-}" /usr/libexec/owrt-init --network-field-query "$3" "$2" && printf . ) || {
		unset "$1"
		return 1
	}
	export "$1=${__network_field_result%.}"
}"#;

// Keep the fallback decision in the caller: a failed first fetch may
// legitimately cause the existing optional second cache load to try again.
const DNS_ORIGINAL: &str = r#"network_get_dnsserver() {
	__network_ifstatus "$1" "$2" "['dns-server'][*]" && return 0

	[ "$3" = 1 -o "$3" = "true" ] && \
		__network_ifstatus "$1" "$2" ".inactive['dns-server'][*]"
}"#;
const DNS_NATIVE: &str = r#"network_get_dnsserver() {
	__network_read_field "$1" "$2" "dns-server" && return 0

	[ "$3" = 1 -o "$3" = "true" ] && \
		__network_read_field "$1" "$2" "inactive-dns-server"
}"#;

// Keep the public IPv6 list assembly intact: its two legacy attempts
// intentionally share the cache but separately retry a failed lookup.
const IPV6_DIRECT: &str = r#"__network_ifstatus "__addr" "$2" "['ipv6-address'][*].address"; then"#;
const IPV6_PREFIX: &str = r#"__network_ifstatus "__addr" "$2" "['ipv6-prefix-assignment'][*]['local-address'].address"; then"#;

const PREFIX_AND_SEARCH: [(&str, &str); 7] = [
    (
        r#"__network_ifstatus "$1" "$2" "['ipv6-address'][0].address""#,
        "ipv6-address",
    ),
    (
        r#"__network_ifstatus "$1" "$2" "['ipv6-prefix-assignment'][0]['local-address'].address""#,
        "delegated-ipv6-address",
    ),
    (
        r#"__network_ifstatus "$1" "$2" "['ipv6-prefix'][0]['address','mask']" "/""#,
        "ipv6-prefix",
    ),
    (
        r#"__network_ifstatus "$1" "$2" "['ipv6-prefix-assignment'][0]['address','mask']" "/""#,
        "ipv6-assigned-prefix",
    ),
    (
        r#"__network_ifstatus "$1" "$2" "['ipv6-prefix'][*]['address','mask']" "/ ""#,
        "ipv6-prefixes",
    ),
    (
        r#"__network_ifstatus "$1" "$2" "['ipv6-prefix-assignment'][*]['address','mask']" "/ ""#,
        "ipv6-assigned-prefixes",
    ),
    (
        r#"__network_ifstatus "$1" "$2" "['dns-search'][*]""#,
        "dns-search",
    ),
];
const INACTIVE_SEARCH: &str = r#"__network_ifstatus "$1" "$2" ".inactive['dns-search'][*]""#;

const SUBNET_FIRST_ORIGINAL: &str = r#"network_get_subnet6() {
	local __nets __addr

	if network_get_subnets6 __nets "$2"; then
		# Attempt to return first non-fe80::/10, non-fc::/7 range
		for __addr in $__nets; do
			case "$__addr" in fe[8ab]?:*|f[cd]??:*)
				continue
			esac
			export "$1=$__addr"
			return 0
		done

		# Attempt to return first non-fe80::/10 range
		for __addr in $__nets; do
			case "$__addr" in fe[8ab]?:*)
				continue
			esac
			export "$1=$__addr"
			return 0
		done

		# Return first item
		for __addr in $__nets; do
			export "$1=$__addr"
			return 0
		done
	fi

	unset "$1"
	return 1
}"#;
const SUBNET_LIST_ORIGINAL: &str = r#"network_get_subnets6() {
	local __addr __mask
	local __list=""

	if __network_ifstatus "__addr" "$2" "['ipv6-address'][*]['address','mask']" "/ "; then
		for __addr in $__addr; do
			__list="${__list:+$__list }${__addr}"
		done
	fi

	if __network_ifstatus "__addr" "$2" "['ipv6-prefix-assignment'][*]['local-address'].address" && \
	   __network_ifstatus "__mask" "$2" "['ipv6-prefix-assignment'][*].mask"; then
		for __addr in $__addr; do
			__list="${__list:+$__list }${__addr}/${__mask%% *}"
			__mask="${__mask#* }"
		done
	fi

	if [ -n "$__list" ]; then
		export "$1=$__list"
		return 0
	fi

	unset "$1"
	return 1
}"#;
const SUBNET_FIRST_NATIVE: &str = r#"__network_subnet6() {
	local scope=both
	__network_load_cache
	[ -n "${__NETWORK_CACHE-}" ] || scope=delegated
	__network_read_field "$1" "$2" "$scope-$3"
}

network_get_subnet6() {
	__network_subnet6 "$1" "$2" subnet6
}"#;
const SUBNET_LIST_NATIVE: &str = r#"network_get_subnets6() {
	__network_subnet6 "$1" "$2" subnets6
}"#;

const GATEWAY4: &str = r#".route[@.target='0.0.0.0' && !@.table].nexthop"#;
const GATEWAY6: &str = r#".route[@.target='::' && !@.table].nexthop"#;

const WAN_ORIGINAL: &str = r#"__network_wan()
{
	__network_ifstatus "$1" "" \
		"[@.route[@.target='$2' && !@.table]].interface" "" 1 && \
			return 0

	[ "$3" = 1 -o "$3" = "true" ] && \
		__network_ifstatus "$1" "" \
			"[@.inactive.route[@.target='$2' && !@.table]].interface" "" 1
}

# find the logical interface which holds the current IPv4 default route
# 1: destination variable
# 2: consider inactive default routes if "true" (optional)
network_find_wan() { __network_wan "$1" "0.0.0.0" "$2"; }

# find the logical interface which holds the current IPv6 default route
# 1: destination variable
# 2: consider inactive default routes if "true" (optional)
network_find_wan6() { __network_wan "$1" "::" "$2"; }"#;
const WAN_NATIVE: &str = r#"# find the logical interface which holds the current IPv4 default route
# 1: destination variable
# 2: consider inactive default routes if "true" (optional)
network_find_wan() {
	__network_read_field "$1" "" wan4 && return 0
	[ "$2" = 1 -o "$2" = true ] && __network_read_field "$1" "" inactive-wan4
}

# find the logical interface which holds the current IPv6 default route
# 1: destination variable
# 2: consider inactive default routes if "true" (optional)
network_find_wan6() {
	__network_read_field "$1" "" wan6 && return 0
	[ "$2" = 1 -o "$2" = true ] && __network_read_field "$1" "" inactive-wan6
}"#;

const DEVICE_TRANSITIONS: &str = r#"network_defer_device()
{
	ubus call network.device set_state \
		"$(printf '{ "name": "%s", "defer": true }' "$1")" 2>/dev/null
}

# continue netifd actions on the given linux network device
# 1: device name
network_ready_device()
{
	ubus call network.device set_state \
		"$(printf '{ "name": "%s", "defer": false }' "$1")" 2>/dev/null
}"#;
const DEVICE_NATIVE: &str = r#"network_defer_device()
{
	/usr/libexec/owrt-init --network-device-transition defer "$1"
}

# continue netifd actions on the given logical interface
# 1: device name
network_ready_device()
{
	/usr/libexec/owrt-init --network-device-transition ready "$1"
}"#;

fn old(name: &str, field: &str) -> String {
    let body = match field {
        "ipv4-address" => r#"__network_ifstatus "$1" "$2" "['ipv4-address'][0].address";"#,
        "ipv4-addresses" => r#"__network_ifstatus "$1" "$2" "['ipv4-address'][*].address""#,
        "ipv4-subnets" => {
            r#"__network_ifstatus "$1" "$2" "['ipv4-address'][*]['address','mask']" "/ ""#
        }
        "ipv4-subnet" => {
            r#"__network_ifstatus "$1" "$2" "['ipv4-address'][0]['address','mask']" "/""#
        }
        _ => return format!(r#"{name}() {{ __network_ifstatus "$1" "$2" ".{field}"; }}"#),
    };
    format!("{name}() {{\n\t{body}\n}}")
}

pub(super) fn patch(original: &str) -> io::Result<String> {
    if original.matches(OPEN).count() != 1 || original.matches(AFTER_CACHE).count() != 1 {
        return Err(Error::other("unexpected network.sh device query"));
    }
    let (before, tail) = original.split_once(OPEN).unwrap();
    let (cache, legacy) = tail.split_once(AFTER_CACHE).unwrap();
    let (_, after) = legacy
        .split_once("\n}\n\n")
        .ok_or_else(|| Error::other("missing end of legacy network query"))?;
    let mut shell = format!(
        "{before}__network_load_cache() {{\n\tlocal __tmp\n\n{cache}\n\treturn 0\n}}\n\n{NATIVE}\n\n{after}"
    );
    for (name, field) in QUERIES {
        let previous = old(name, field);
        if shell.matches(&previous).count() != 1 {
            return Err(Error::other(format!("unexpected network.sh {name} query")));
        }
        let wrapper = format!(r#"{name}() {{ __network_read_field "$1" "$2" "{field}"; }}"#);
        shell = shell.replacen(&previous, &wrapper, 1);
    }
    for (previous, field) in [
        (IPV6_DIRECT, "ipv6-addresses"),
        (IPV6_PREFIX, "delegated-ipv6-addresses"),
    ] {
        if shell.matches(previous).count() != 1 {
            return Err(Error::other(format!("unexpected network.sh {field} query")));
        }
        let wrapper = format!(r#"__network_read_field "__addr" "$2" "{field}"; then"#);
        shell = shell.replacen(previous, &wrapper, 1);
    }
    for (old, field) in PREFIX_AND_SEARCH
        .into_iter()
        .chain([(INACTIVE_SEARCH, "inactive-dns-search")])
    {
        if shell.matches(old).count() != 1 {
            return Err(Error::other(format!("unexpected network.sh {field} query")));
        }
        let wrapper = format!(r#"__network_read_field "$1" "$2" "{field}""#);
        shell = shell.replacen(old, &wrapper, 1);
    }
    for (old, native) in [
        (SUBNET_FIRST_ORIGINAL, SUBNET_FIRST_NATIVE),
        (SUBNET_LIST_ORIGINAL, SUBNET_LIST_NATIVE),
    ] {
        if shell.matches(old).count() != 1 {
            return Err(Error::other("unexpected network.sh IPv6 subnet helper"));
        }
        shell = shell.replacen(old, native, 1);
    }
    for (selector, active, inactive) in [
        (GATEWAY4, "gateway4", "inactive-gateway4"),
        (GATEWAY6, "gateway6", "inactive-gateway6"),
    ] {
        for (prefix, field) in [("", active), (".inactive", inactive)] {
            let previous = format!(r#"__network_ifstatus "$1" "$2" "{prefix}{selector}" "" 1"#);
            let native = format!(r#"__network_read_field "$1" "$2" "{field}""#);
            if shell.matches(&previous).count() != 1 {
                return Err(Error::other(format!("unexpected network.sh {field} query")));
            }
            shell = shell.replacen(&previous, &native, 1);
        }
    }
    if shell.matches(WAN_ORIGINAL).count() != 1 {
        return Err(Error::other("unexpected network.sh WAN selection"));
    }
    shell = shell.replacen(WAN_ORIGINAL, WAN_NATIVE, 1);
    if shell.matches(DNS_ORIGINAL).count() != 1 {
        return Err(Error::other("unexpected network.sh DNS server query"));
    }
    if shell.matches(UP_ORIGINAL).count() != 1 {
        return Err(Error::other("unexpected network.sh interface state query"));
    }
    if shell.matches(DEVICE_TRANSITIONS).count() != 1 {
        return Err(Error::other("unexpected network.sh device transitions"));
    }
    let shell = shell
        .replacen(DEVICE_TRANSITIONS, DEVICE_NATIVE, 1)
        .replacen(DNS_ORIGINAL, DNS_NATIVE, 1)
        .replacen(UP_ORIGINAL, UP_NATIVE, 1);
    if shell.contains("__network_ifstatus") {
        return Err(Error::other("unmigrated private network query caller"));
    }
    Ok(shell)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_is_shared_without_changing_legacy_fetch_or_other_queries() {
        let cache = "\t# fetch once";
        let originals = QUERIES.map(|(name, field)| old(name, field)).join("\n");
        let additional = PREFIX_AND_SEARCH.map(|(old, _)| old).join("\n");
        let gateway = [GATEWAY4, GATEWAY6]
            .into_iter()
            .flat_map(|selector| {
                ["", ".inactive"].map(|prefix| {
                    format!(r#"__network_ifstatus "$1" "$2" "{prefix}{selector}" "" 1"#)
                })
            })
            .collect::<Vec<_>>()
            .join("\n");
        let input = format!(
            "before\n{OPEN}{cache}{AFTER_CACHE}old)\n}}\n\n{originals}\n{DNS_ORIGINAL}\n{IPV6_DIRECT}\n{IPV6_PREFIX}\n{UP_ORIGINAL}\n{additional}\n{INACTIVE_SEARCH}\n{gateway}\n{SUBNET_FIRST_ORIGINAL}\n{SUBNET_LIST_ORIGINAL}\n{WAN_ORIGINAL}\n{DEVICE_TRANSITIONS}\nafter\n"
        );
        let output = patch(&input).unwrap();
        assert_eq!(output.matches(cache).count(), 1);
        assert!(!output.contains("__network_ifstatus"));
        assert!(!output.contains("jsonfilter"));
        assert!(patch(&format!("{input}__network_ifstatus additional")).is_err());
        assert_eq!(output.matches(NATIVE).count(), 1);
        assert!(
            output
                .contains(r#"network_get_protocol() { __network_read_field "$1" "$2" "proto"; }"#)
        );
        assert!(
            output
                .contains(r#"network_get_physdev() { __network_read_field "$1" "$2" "device"; }"#)
        );
        assert!(
            output.contains(
                r#"network_get_device() { __network_read_field "$1" "$2" "l3_device"; }"#
            )
        );
        assert!(output.contains(
            r#"network_get_ipaddr() { __network_read_field "$1" "$2" "ipv4-address"; }"#
        ));
        assert!(
            output.contains(
                r#"network_get_subnet() { __network_read_field "$1" "$2" "ipv4-subnet"; }"#
            )
        );
        assert!(output.contains(DNS_NATIVE));
        assert!(output.contains(UP_NATIVE));
        assert!(output.contains(WAN_NATIVE));
        assert!(output.contains(DEVICE_NATIVE));
        assert!(!output.contains(DEVICE_TRANSITIONS));
        assert!(output.contains(SUBNET_FIRST_NATIVE));
        assert!(output.contains(SUBNET_LIST_NATIVE));
        assert!(!output.contains(WAN_ORIGINAL));
        for name in [
            "gateway4",
            "gateway6",
            "inactive-gateway4",
            "inactive-gateway6",
        ] {
            assert!(output.contains(&format!(r#"__network_read_field "$1" "$2" "{name}""#)));
        }
        for (old, field) in PREFIX_AND_SEARCH
            .into_iter()
            .chain([(INACTIVE_SEARCH, "inactive-dns-search")])
        {
            assert!(!output.contains(old));
            assert!(output.contains(&format!(r#"__network_read_field "$1" "$2" "{field}""#)));
        }
        assert!(!output.contains(UP_ORIGINAL));
        for (name, field) in [
            ("network_get_uptime", "uptime"),
            ("network_get_metric", "metric"),
        ] {
            assert!(output.contains(&format!(
                r#"{name}() {{ __network_read_field "$1" "$2" "{field}"; }}"#
            )));
        }
        assert!(output.contains(
            r#"network_get_ipaddrs() { __network_read_field "$1" "$2" "ipv4-addresses"; }"#
        ));
        assert!(output.contains(r#"__network_read_field "__addr" "$2" "ipv6-addresses""#));
        assert!(
            output.contains(r#"__network_read_field "__addr" "$2" "delegated-ipv6-addresses""#)
        );
        assert!(output.starts_with("before\n"));
        assert!(output.ends_with("after\n"));
        assert!(patch(&format!("{input}{input}")).is_err());
        assert!(patch("missing").is_err());
    }
}
