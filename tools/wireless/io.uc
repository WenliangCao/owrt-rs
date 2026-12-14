// Test-only adapter: no host networking, no commands and no writes. Only
// read the exact image's four schemas and emulate the pinned oracle's I/O.
'use strict';
import * as actual from 'fs';
export function readfile(path) {
    if (path && index(path, "/usr/share/schema/wireless.wifi-") == 0)
        return actual.readfile(path);
    if (path == '/etc/board.json') return sprintf('%J', global.case_data.board ?? {});
    if (!path) return null;
    switch (split(path, '/')[-1]) {
    case 'index': return index(path, "/phy9/") >= 0 ? "9\n" : "0\n";
    case 'address_mask': return "ff:ff:ff:ff:ff:ff\n";
    case 'macaddress':
    case 'addresses':
    case 'macaddr': return "02:1a:2b:3c:4d:50\n";
    }
    return null;
};
export function writefile(path, data) {
    global.files[path] = data;
    return length(data);
};
export function open(path,mode) {
    if (mode == 'r' && path == '/dev/urandom' && global.case_data.boundaries)
        return { read:function(n){if (n != 6) die('unexpected length'); return 'ABCDEF';} };
    if (mode == 'r') die('unexpected file read');
    if (mode != 'a' || global.files[path] == null) global.files[path] = '';
    return { write: function(s) {global.files[path] += s;}, close:function(){} };
};
export function stat(path) {return path == '/etc/ssl/certs/ca-certificates.crt';};
export function access(path) {return true;};
export function realpath(path) {
    if (path && index(path, '/sys/') == 0) return '/sys/devices/platform/wifi';
    return '/usr/sbin/wpad';
};
export function lsdir(path){return ['phy0'];};
export function rename(from,to){global.files[to]=global.files[from];delete global.files[from];};
export function unlink(path){delete global.files[path];};
export function glob(path){
    // Exercise kernel index sorting. The selected phy stays at offset zero.
    return index(path, '/device/ieee80211/') >= 0 ? ['phy9','phy0'] : ['phy0'];
};
export function readlink(path){return null;};
export function basename(path){return path;};
export function popen(cmd){
    push(global.commands,cmd);
    let args=split(cmd,' ');
    let phy=split(args[2],':');
    let params={};
    for (let arg in slice(args,4)) {
        let parts=split(arg,'=',2);
        params[parts[0]]=parts[1];
    }
    let mac=global.phy_open(phy[0],phy[1]).macaddr_generate(params);
    return { read:function(){return mac + '\n';},close:function(){} };
};
