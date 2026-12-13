//! Byte-preserving object names used by rpcd file and the CGI helpers.
//! These functions do not grant access or resolve session policy.
use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::{OsStrExt, OsStringExt};

/// OpenWrt lexical path, not realpath: collapse slash runs, /./, /x/..
/// and a trailing slash. Empty input has no object; root stays root.
pub fn canonicalize_bytes(p: &[u8]) -> Option<Vec<u8>> {
    if p.is_empty() {
        return None;
    }
    let mut out: Vec<u8> = Vec::with_capacity(p.len());
    let mut i = 0;
    while i < p.len() {
        if p[i] != b'/' {
            out.push(p[i]);
            i += 1;
            continue;
        }
        if p.get(i + 1) == Some(&b'/') {
            i += 1;
            continue;
        }
        if p.get(i + 1) == Some(&b'.') {
            if matches!(p.get(i + 2), None | Some(b'/')) {
                i += 2;
                continue;
            }
            if p.get(i + 2) == Some(&b'.') && matches!(p.get(i + 3), None | Some(b'/')) {
                while let Some(last) = out.pop() {
                    if last == b'/' {
                        break;
                    }
                }
                i += 3;
                continue;
            }
        }
        out.push(b'/');
        i += 1;
    }
    if out.len() > 1 && out.last() == Some(&b'/') {
        out.pop();
    } else if out.is_empty() {
        out.push(b'/');
    }
    Some(out)
}

/// First regular file as given or in the OpenWrt PATH search. This only
/// resolves a name: check the relevant ACL and exec the exact selected path.
pub fn exec_lookup_os(cmd: &OsStr) -> Option<OsString> {
    if fs::metadata(cmd).map(|m| m.is_file()).unwrap_or(false) {
        return Some(cmd.to_owned());
    }
    let search = std::env::var_os("PATH").unwrap_or_else(|| "/bin:/usr/bin:/sbin:/usr/sbin".into());
    for dir in search.as_bytes().split(|&b| b == b':') {
        // C concatenates even when cmd starts with '/', unlike Path::join.
        let mut p = dir.to_vec();
        p.push(b'/');
        p.extend_from_slice(cmd.as_bytes());
        let p = OsString::from_vec(p);
        if fs::metadata(&p).map(|m| m.is_file()).unwrap_or(false) {
            return Some(p);
        }
    }
    None
}
