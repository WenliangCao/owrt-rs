#!/bin/sh
# Report what a network config uses that netifd-rs does not implement. Run it
# BEFORE flashing with the config kept: sysupgrade restores /etc/config/network
# as it is, and the new image would come up without those devices or rules.
#
#   ssh root@192.168.1.1 uci show network | sh tools/check_network_config.sh
#
# Exit status: 0 nothing unsupported, 1 something is, 2 no config was read.
# components/netifd/src/config.rs warns about the same things at run time.
set -eu
awk -v quote="'" '
function unquote(value) {
    gsub("^" quote "|" quote "$", "", value)
    return value
}
function report(section, what) { print "unsupported: network." section ": " what; bad = 1 }
function vlan(name) { return index(name, ".") > 0 }

/^network\./ {
    eq = index($0, "=")
    if (!eq) next
    path = substr($0, 9, eq - 9)
    value = substr($0, eq + 1)
    dot = index(path, ".")
    if (!dot) {
        order[++n] = path
        kind[path] = value
        next
    }
    section = substr(path, 1, dot - 1)
    option[section, substr(path, dot + 1)] = value
}

END {
    if (!n) { print "check_network_config: no network config on stdin" > "/dev/stderr"; exit 2 }
    tunnels = " 6in4 6rd 6to4 dslite map ipip gre gretap grev6 grev6tap vti vti6 vxlan vxlan6 xfrm "
    for (i = 1; i <= n; i++) {
        s = order[i]; k = kind[s]
        type = unquote(option[s, "type"])
        if (k ~ /^(rule|rule6|switch|switch_vlan|switch_port|bridge-vlan|alias)$/) {
            report(s, "section type " k)
        } else if (k == "device") {
            if (type != "" && type != "bridge") report(s, "device type " type)
            else if (vlan(unquote(option[s, "name"]))) report(s, "VLAN device " unquote(option[s, "name"]))
            ports = option[s, "ports"] != "" ? option[s, "ports"] : option[s, "ifname"]
            count = split(ports, port, " ")
            for (p = 1; p <= count; p++)
                if (substr(unquote(port[p]), 1, 1) == "@") report(s, "alias bridge port " unquote(port[p]))
                else if (vlan(unquote(port[p]))) report(s, "VLAN bridge port " unquote(port[p]))
        } else if (k == "interface") {
            if (unquote(option[s, "disabled"]) == "1") continue
            device = unquote(option[s, "device"])
            if (device == "") device = unquote(option[s, "ifname"])
            proto = unquote(option[s, "proto"])
            if (type == "bridge") report(s, "bridge declared in the interface; use a config device section")
            # "@wan", an interface on top of another one, is supported
            if (substr(device, 1, 1) != "@" && vlan(device)) report(s, "VLAN device " device)
            if (index(tunnels, " " proto " ")) report(s, "tunnel protocol " proto)
        }
    }
    if (bad) {
        print "These parts of the network will not work on this image. Do not flash with the config kept."
        exit 1
    }
    print "network config: nothing unsupported"
}
'
