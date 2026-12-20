//! Small self-contained helpers: MD5, Base64, file.c path canonicalisation,
//! passwd/group lookups, statvfs/uname via FFI.

use std::io::{BufRead, BufReader};

#[cfg(test)]
pub use owrt_ubus::digest::md5;

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

// --------------------------------------------------------------- Base64

pub use owrt_ubus::base64::{decode as b64_decode, encode as b64_encode};

// ------------------------------------------------------- path handling

/// file.c `rpc_canonicalize_path`: collapse `//`, `/./`, `/x/../`, strip a
/// trailing slash (except for `/`). Returns None for an empty path.
#[cfg(test)]
fn canonicalize(path: &str) -> Option<String> {
    String::from_utf8(canonicalize_bytes(path.as_bytes())?).ok()
}

pub use owrt_ubus::file_acl::canonicalize_bytes;

/// Read a text file the way the C code consumes it with fgets/strtok: byte
/// by byte, so one non-UTF-8 byte does not make the whole file unreadable.
/// Invalid sequences become U+FFFD for these text-only consumers. File RPCs
/// use bytes throughout, including blobmsg STRING values.
pub fn read_lossy(path: &str) -> std::io::Result<String> {
    std::fs::read(path).map(|b| String::from_utf8_lossy(&b).into_owned())
}

// ---------------------------------------------------- passwd / group

#[inline]
fn parse_u32_ascii(b: &[u8]) -> Option<u32> {
    if b.is_empty() {
        return None;
    }
    let mut v = 0u32;
    for &c in b {
        if !c.is_ascii_digit() {
            return None;
        }
        v = v.checked_mul(10)?.checked_add((c - b'0') as u32)?;
    }
    Some(v)
}

#[inline]
fn match_passwd_line(line: &[u8], had_nl: bool, id: u32) -> Option<&[u8]> {
    let line = if had_nl {
        line.strip_suffix(b"\r").unwrap_or(line)
    } else {
        line
    };
    let mut fields = line.split(|&b| b == b':');
    let name = fields.next()?;
    if parse_u32_ascii(fields.nth(1)?) == Some(id) {
        Some(name)
    } else {
        None
    }
}

fn lookup_name(path: &str, id: u32) -> Option<String> {
    use std::io::{Read, Seek};
    let mut file = std::fs::File::open(path).ok()?;
    let mut buf = [0u8; 2048];
    let mut used = 0usize;
    loop {
        let n = loop {
            match file.read(&mut buf[used..]) {
                Ok(n) => break n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => return None,
            }
        };
        let end = used + n;
        if end == 0 {
            return None;
        }
        let mut start = 0usize;
        while let Some(nl) = buf[start..end].iter().position(|&b| b == b'\n') {
            if let Some(name) = match_passwd_line(&buf[start..start + nl], true, id) {
                return Some(String::from_utf8_lossy(name).into_owned());
            }
            start += nl + 1;
        }
        if n == 0 {
            return match_passwd_line(&buf[start..end], false, id)
                .map(|name| String::from_utf8_lossy(name).into_owned());
        }
        let rem = end - start;
        if rem == buf.len() {
            // Line exceeds stack buffer; fall back to the general BufRead path.
            file.rewind().ok()?;
            return lookup_name_in(&mut BufReader::with_capacity(512, file), id);
        }
        buf.copy_within(start..end, 0);
        used = rem;
    }
}

fn lookup_name_in(reader: &mut impl BufRead, id: u32) -> Option<String> {
    let mut line = Vec::new();
    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line).ok()? == 0 {
            return None;
        }
        let had_nl = if line.last() == Some(&b'\n') {
            line.pop();
            true
        } else {
            false
        };
        if let Some(name) = match_passwd_line(&line, had_nl, id) {
            return Some(String::from_utf8_lossy(name).into_owned());
        }
    }
}

pub fn user_name(uid: u32) -> Option<String> {
    lookup_name("/etc/passwd", uid)
}

pub fn group_name(gid: u32) -> Option<String> {
    lookup_name("/etc/group", gid)
}

/// Display names for one file response. Repeated consecutive IDs use the name
/// observed first in this response; a new response always opens current files.
/// Two slots bound storage independently of directory size. These names are
/// never used for permissions or session identity.
#[derive(Default)]
pub struct IdentityNames {
    user: LastName,
    group: LastName,
}

#[derive(Default)]
struct LastName(Option<(u32, Option<String>)>);

impl LastName {
    fn get(&mut self, id: u32, lookup: impl FnOnce() -> Option<String>) -> Option<&str> {
        if self.0.as_ref().map(|entry| entry.0) != Some(id) {
            self.0 = Some((id, lookup()));
        }
        self.0.as_ref().and_then(|entry| entry.1.as_deref())
    }
}

impl IdentityNames {
    pub fn user(&mut self, uid: u32) -> Option<&str> {
        self.user.get(uid, || user_name(uid))
    }

    pub fn group(&mut self, gid: u32) -> Option<&str> {
        self.group.get(gid, || group_name(gid))
    }
}

// ----------------------------------------------------------- system metadata

pub fn statvfs_of(path: &str) -> Option<rustix::fs::StatVfs> {
    rustix::fs::statvfs(path).ok()
}

/// `uname().machine`
pub fn machine() -> String {
    rustix::system::uname()
        .machine()
        .to_string_lossy()
        .into_owned()
}

pub fn sync_all() {
    rustix::fs::sync();
}

/// Install a complete configuration in its own directory. A failed write
/// keeps the original file intact. As with rollback, follow existing links
/// but never replace a dangling link. An error syncing the directory can
/// occur after the new file became visible.
pub fn install_config(
    path: &str,
    mut input: impl std::io::Read,
    absent: std::fs::Permissions,
) -> std::io::Result<()> {
    use std::fs;
    use std::os::unix::fs::MetadataExt;
    let destination = match fs::canonicalize(path) {
        Ok(path) => path,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            match fs::symlink_metadata(path) {
                // An existing dangling link is not a missing destination. Keep
                // it and the snapshot so a later retry can restore its target.
                Ok(_) => return Err(error),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => path.into(),
                Err(error) => return Err(error),
            }
        }
        Err(error) => return Err(error),
    };
    let metadata = match fs::metadata(&destination) {
        Ok(metadata) => Some(metadata),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    let permissions = match &metadata {
        Some(metadata) if !metadata.is_file() => {
            return Err(std::io::Error::other("not a regular config file"))
        }
        Some(metadata) => metadata.permissions(),
        None => absent,
    };
    let parent = destination
        .parent()
        .ok_or_else(|| std::io::Error::other("config destination has no parent"))?;
    let template = parent.join(".rpcd-rollback-XXXXXX");
    let (mut output, temporary) = owrt_uci::sys::mkstemp(&template.to_string_lossy())?;
    let result = (|| {
        std::io::copy(&mut input, &mut output)?;
        if let Some(metadata) = &metadata {
            rustix::fs::fchown(
                &output,
                Some(rustix::process::Uid::from_raw(metadata.uid())),
                Some(rustix::process::Gid::from_raw(metadata.gid())),
            )?;
        }
        // chown may clear set-id bits, so restore the mode afterwards.
        output.set_permissions(permissions)?;
        output.sync_all()?;
        fs::rename(&temporary, &destination)?;
        fs::File::open(parent)?.sync_all()
    })();
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_name_slots_are_per_response_and_do_not_mix_ids() {
        let mut slot = LastName::default();
        assert_eq!(slot.get(1, || Some("first".into())), Some("first"));
        assert_eq!(
            slot.get(1, || panic!("same response and ID")),
            Some("first")
        );
        assert_eq!(slot.get(2, || None), None);
        assert_eq!(
            slot.get(2, || panic!("missing identity is also a result")),
            None
        );
        assert_eq!(slot.get(1, || Some("changed".into())), Some("changed"));
        let mut next_response = LastName::default();
        assert_eq!(
            next_response.get(1, || Some("new response".into())),
            Some("new response")
        );
    }

    #[test]
    fn identity_lookup_handles_fragmented_lines_raw_names_and_duplicate_ids() {
        let bytes = b"invalid\nwrong:x:not-a-number\nus\xffer:x:41:9::/tmp:/bin/false\r\nlater:x:41:9\nlast:x:42";
        let mut input = BufReader::with_capacity(3, std::io::Cursor::new(bytes));
        assert_eq!(
            lookup_name_in(&mut input, 41).as_deref(),
            Some("us\u{fffd}er")
        );
        let mut input = BufReader::with_capacity(3, std::io::Cursor::new(bytes));
        assert_eq!(lookup_name_in(&mut input, 42).as_deref(), Some("last"));
        assert_eq!(
            lookup_name_in(&mut std::io::Cursor::new(b"last:x:42\r"), 42),
            None
        );
        assert_eq!(
            lookup_name_in(&mut std::io::Cursor::new(b"last:x:42\r\n"), 42).as_deref(),
            Some("last")
        );
    }

    #[test]
    fn identity_lookup_reopens_the_current_file() {
        let path = std::env::temp_dir().join(format!("rpcd-identity-{}", std::process::id()));
        let mut file = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&path)
            .unwrap();
        std::io::Write::write_all(&mut file, b"first:x:7\n").unwrap();
        drop(file);
        assert_eq!(
            lookup_name(path.to_str().unwrap(), 7).as_deref(),
            Some("first")
        );
        let mut response = LastName::default();
        assert_eq!(
            response.get(7, || lookup_name(path.to_str().unwrap(), 7)),
            Some("first")
        );
        std::fs::write(&path, b"changed:x:7\n").unwrap();
        assert_eq!(
            lookup_name(path.to_str().unwrap(), 7).as_deref(),
            Some("changed")
        );
        assert_eq!(
            response.get(7, || lookup_name(path.to_str().unwrap(), 7)),
            Some("first")
        );
        let mut next_response = LastName::default();
        assert_eq!(
            next_response.get(7, || lookup_name(path.to_str().unwrap(), 7)),
            Some("changed")
        );
        std::fs::remove_file(&path).unwrap();
        assert_eq!(lookup_name(path.to_str().unwrap(), 7), None);
    }

    #[test]
    fn md5_known() {
        assert_eq!(hex(&md5(b"")), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(
            hex(&md5(b"The quick brown fox jumps over the lazy dog")),
            "9e107d9d372bb6826bd81d3542a419d6"
        );
        assert_eq!(hex(&md5(&[b'a'; 1000])), "cabe45dcc9ae5b66ba86600cca6b8ba8");
    }

    #[test]
    fn base64() {
        assert_eq!(b64_encode(b"hello"), "aGVsbG8=");
        assert_eq!(b64_encode(b""), "");
        assert_eq!(b64_decode(b"aGVsbG8=").unwrap(), b"hello");
        // libubox consumes whole quartets: whitespace is skipped but the
        // non-whitespace length must stay a multiple of 4.
        assert_eq!(b64_decode(b"aGVs\nbG8=").unwrap(), b"hello");
        assert!(b64_decode(b"a$").is_none());
        assert!(b64_decode(b"aGVsbG8").is_none()); // 7 chars, unpadded
        assert!(b64_decode(b"Q").is_none()); // single char
        assert!(b64_decode(b"QQ=").is_none()); // incomplete quartet
        assert_eq!(b64_decode(b"QQ==").unwrap(), b"A");
        assert_eq!(b64_decode(b"QU JD").unwrap(), b"ABC"); // embedded ws
    }

    #[test]
    fn base64_rejects_nonzero_padding_bits() {
        for input in [
            b"QR==".as_slice(),
            b"Qf==",
            b"QUJ=",
            b"Q U J =",
            b"////QR==",
        ] {
            assert!(b64_decode(input).is_none(), "{input:?}");
        }
        for (input, expected) in [
            (b"QQ==".as_slice(), b"A".as_slice()),
            (b"QUI=", b"AB"),
            (b"QUJD", b"ABC"),
        ] {
            assert_eq!(b64_decode(input).as_deref(), Some(expected));
        }
    }

    #[test]
    fn canon() {
        assert_eq!(
            canonicalize("/etc//config/./firewall/").unwrap(),
            "/etc/config/firewall"
        );
        assert_eq!(canonicalize("/a/b/../c").unwrap(), "/a/c");
        assert_eq!(canonicalize("/a/../..").unwrap(), "/");
        assert_eq!(canonicalize("/").unwrap(), "/");
        assert_eq!(canonicalize("etc/x").unwrap(), "etc/x");
        assert_eq!(canonicalize(""), None);
    }
}
