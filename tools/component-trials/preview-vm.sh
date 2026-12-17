#!/bin/bash
# Turn the preview root into a shell-vm.sh root: start from the VM's stock
# root (armsr modules, hwsim radios, VM network, test key) and copy every
# preview path over it except those VM adaptations. Then run it with
#   shell-vm.sh run W preview boot|upgrade|powercut|web|cross
#   preview-vm.sh W ROOT    W = shell-vm.sh work dir (stock.sq), ROOT = preview root
set -euo pipefail
W=$(realpath "$1") R=$(realpath "$2")
cd "$W"
sudo rm -rf sq-preview; sudo unsquashfs -q -no-progress -d sq-preview stock.sq > /dev/null
sudo rsync -aH --exclude=/lib/modules/ --exclude=/etc/modules.d/ --exclude=/etc/modules-boot.d/ \
	--exclude=/etc/dropbear/ --exclude=/etc/config/network --exclude=/etc/config/wireless \
	--exclude=/etc/config/dhcp --exclude=/dev/ "$R/" sq-preview/
# Same VM-only services as the stock VM root.
for f in owrt-s4 ubihealthd mt7981b-datapath-tune; do sudo rm -f sq-preview/etc/rc.d/[SK]*$f; done
sudo rsync -rlpgoDcn --delete --out-format='%n' "$R/" sq-preview/ --exclude=/dev/ \
	| sed 's/^deleting //' | grep -vE '^(lib/modules/|etc/modules\.d/|etc/modules-boot\.d/|etc/dropbear/|etc/config/(dhcp|network|wireless)$|etc/rc\.d/[SK][0-9]+(owrt-s4|ubihealthd|mt7981b-datapath-tune)$)' \
	| sed 's/^/unexpected vs preview root: /' || echo "vs preview root: only VM adaptations differ"
sudo mksquashfs sq-preview preview.sq -comp xz -b 256k -noappend -no-progress -quiet > /dev/null
sudo chown "$(id -u)" preview.sq; sudo rm -rf sq-preview
echo "preview $(stat -c %s preview.sq) B"
