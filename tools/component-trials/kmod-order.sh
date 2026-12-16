#!/bin/bash
# Compare which modules, in which order and with which parameters, the stock
# and the native loader ask the kernel to load, for a real image root. Nothing
# is loaded: CAP_SYS_MODULE is dropped and strace answers the calls itself.
#   kmod-order.sh ROOT UCI_RS      ROOT: scratch copy of an unpacked image
set -eu
r=$(realpath "$1"); t=$(mktemp -d); trap 'sudo rm -rf "$t"' EXIT
safe="setpriv --bounding-set -sys_module --inh-caps -sys_module"
[ $(( 0x$(sudo $safe sed -n 's/CapEff:\t//p' /proc/self/status) >> 16 & 1 )) = 0 ]
[ -d "$r/lib/modules/$(uname -r)" ] || mv "$r"/lib/modules/* "$r/lib/modules/$(uname -r)"
mkdir -p "$r/proc" "$r/dev" "$r/sbin/n"; : > "$r/proc/modules"; : > "$r/dev/kmsg"; cp "$2" "$r/sbin/n/kmodloader"
stat -c '%s %n' "$r/lib/modules/$(uname -r)"/*.ko | sed 's#/.*/##' > "$t/sizes"
for d in modules-boot.d modules.d; do
	for b in /sbin/kmodloader /sbin/n/kmodloader; do o=$t/$(echo "$b" | tr / _)
		sudo $safe strace -f -s 300 -e trace=init_module,finit_module -e inject=init_module,finit_module:retval=0 -o "$o" chroot "$r" $b "/etc/$d/" < /dev/null
		sudo grep init_module "$o" | sed -E 's/.*, ([0-9]+), "(.*)"\).*/\1 \2/' | while read -r s p; do echo "$(awk -v s="$s" '$1==s{printf "%s|",$2}' "$t/sizes") $p"; done > "$o.seq"; done
	[ -s "$t/_sbin_kmodloader.seq" ] || { echo "$d: nothing recorded"; exit 1; }
	diff "$t/_sbin_kmodloader.seq" "$t/_sbin_n_kmodloader.seq" && echo "$d: same order and parameters, $(wc -l < "$t/_sbin_kmodloader.seq") loads"
done
