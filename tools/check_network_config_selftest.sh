#!/bin/sh
# Cases for check_network_config.sh: `uci show network` text in, verdict out.
set -eu
check=$(dirname "$0")/check_network_config.sh
failed=0
base="network.loopback=interface
network.loopback.device='lo'
network.loopback.proto='static'
network.globals=globals
network.@device[0]=device
network.@device[0].name='br-lan'
network.@device[0].type='bridge'
network.@device[0].ports='lan2' 'lan3' 'lan4'
network.lan=interface
network.lan.device='br-lan'
network.lan.proto='static'
network.wan=interface
network.wan.device='wan'
network.wan.proto='dhcp'
network.r1=route
network.r1.target='10.0.0.0/8'"
complete='# changes
# end'

# expect NAME STATUS PATTERN EXTRA_LINES [TAIL]
expect() {
    status=0
    out=$(printf '%s\n%s\n%s\n' "$base" "$4" "${5-$complete}" | sh "$check" 2>&1) || status=$?
    if [ "$status" != "$2" ] || ! printf '%s\n' "$out" | grep -qF -- "$3"; then
        echo "FAIL $1: status $status, wanted $2 and '$3'"; echo "$out"; failed=1
    fi
}
expect plain 0 'nothing unsupported' ''
expect dotted_address 0 'nothing unsupported' "network.lan.ipaddr='192.168.1.1'"
expect policy_rule 1 'section type rule' "network.@rule[0]=rule"
expect bridge_vlan 1 'section type bridge-vlan' "network.@bridge-vlan[0]=bridge-vlan"
expect vlan_type 1 'device type 8021q' "network.v=device
network.v.type='8021q'
network.v.name='iptv'"
expect implicit_vlan 1 'network.wan: VLAN device wan.10' "network.wan.device='wan.10'"
expect vlan_port 1 'VLAN bridge port lan4.20' "network.@device[0].ports='lan2' 'lan4.20'"
expect alias_port 1 'alias bridge port @wan' "network.@device[0].ports='lan2' '@wan'"
expect alias_device 0 'nothing unsupported' "network.wan6=interface
network.wan6.proto='dhcpv6'
network.wan6.device='@wan'"
expect legacy_bridge 1 'bridge declared in the interface' "network.lan.type='bridge'"
expect tunnel 1 'tunnel protocol 6in4' "network.he=interface
network.he.proto='6in4'"
expect ds_lite_without_aftr 1 'tunnel protocol ipip6' "network.t=interface
network.t.proto='ipip6'"
expect no_proto 1 'network.x: interface without a proto' "network.x=interface
network.x.device='lan5'"
expect cut_off 2 'incomplete' '' ''
expect cut_off_in_changes 2 'incomplete' '' '# changes'
expect uncommitted 2 'uncommitted changes' '' "# changes
network.lan.ipaddr='10.1.1.1'
# end"
expect disabled_interface 0 'nothing unsupported' "network.old=interface
network.old.device='wan.7'
network.old.disabled='1'"
status=0; sh "$check" < /dev/null > /dev/null 2>&1 || status=$?
[ "$status" = 2 ] || { echo "FAIL empty: status $status, wanted 2"; failed=1; }
[ "$failed" = 0 ] && echo 'check_network_config: ok'
exit "$failed"
