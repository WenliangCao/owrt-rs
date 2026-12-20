//! Static file serving with uhttpd's path lookup, index files, directory
//! listing, conditional requests and MIME table.

use crate::http::{self, Method, Request, Response};
use std::borrow::Cow;
use std::cell::RefCell;
use std::fs;
use std::io::{self, Read, Write};
use std::os::unix::fs::{FileExt, MetadataExt, PermissionsExt};
use std::path::Path;

pub struct PathInfo {
    /// Canonical physical path (valid UTF-8: built from the docroot and the
    /// decoded URL, or from `canonicalize` lossily).
    pub phys: String,
    /// Where the docroot-relative name starts inside `phys`.
    name_start: usize,
    /// A directory listing is named with a trailing slash the physical
    /// path does not carry; every other name is a suffix of `phys`.
    dir_name: Option<String>,
    pub info: Option<String>,
    pub query: Option<String>,
    pub meta: fs::Metadata,
    /// True when the resolved filesystem entry was a symlink, so MIME lookup
    /// must inspect its immediate link target. False avoids a wasted readlink.
    is_symlink: bool,
}

impl PathInfo {
    /// Path relative to docroot, starting with '/'.
    pub fn name(&self) -> &str {
        if let Some(dir) = &self.dir_name {
            return dir;
        }
        let name = &self.phys[self.name_start..];
        if name.is_empty() {
            "/"
        } else {
            name
        }
    }

    pub fn path(&self) -> &Path {
        Path::new(&self.phys)
    }

    /// A regular file whose name starts `name_start` bytes into `phys`.
    #[cfg(test)]
    pub fn for_test(phys: String, name_start: usize, meta: fs::Metadata) -> Self {
        PathInfo {
            phys,
            name_start,
            dir_name: None,
            info: None,
            query: None,
            meta,
            is_symlink: false,
        }
    }
}

/// `Found` carries the whole record by value: boxing it cost one allocation
/// per static request, and the record is moved once.
#[allow(clippy::large_enum_variant)]
pub enum Lookup {
    Found(PathInfo),
    /// Directory requested without trailing slash: redirect.
    Redirect(String),
    NotFound,
}

/// Fast check for the 99.9% case where a rooted path is already canonical:
/// starts with '/', no "//", no "/." segment (".", ".."), no trailing '/'.
#[inline]
fn is_canonical_rooted(bytes: &[u8]) -> bool {
    if bytes.is_empty() || bytes[0] != b'/' {
        return false;
    }
    if bytes.len() == 1 {
        return true;
    }
    if bytes[bytes.len() - 1] == b'/' {
        return false;
    }
    let mut i = 0;
    while i + 1 < bytes.len() {
        if bytes[i] == b'/' {
            let next = bytes[i + 1];
            if next == b'/' {
                return false;
            }
            if next == b'.' {
                if i + 2 == bytes.len() || bytes[i + 2] == b'/' {
                    return false;
                }
                if bytes[i + 2] == b'.' && (i + 3 == bytes.len() || bytes[i + 3] == b'/') {
                    return false;
                }
            }
        }
        i += 1;
    }
    true
}

/// Stat via `lstat` first: for regular non-symlink files (99.9% of requests),
/// one syscall yields both target metadata and `is_symlink = false`, avoiding
/// a separate `readlink()` syscall and 256-byte allocation on every serve.
#[inline]
fn resolve_metadata(path: &str) -> io::Result<(fs::Metadata, bool)> {
    let lmeta = fs::symlink_metadata(path)?;
    if lmeta.file_type().is_symlink() {
        Ok((fs::metadata(path)?, true))
    } else {
        Ok((lmeta, false))
    }
}

/// `canonpath` on a path that starts with '/', rewriting it in place: the
/// canonical form is never longer than such an input. The hot path of
/// `lookup` canonicalizes the full docroot+URL string this way instead of
/// allocating a second copy.
fn canonpath_in_place(path: &mut String) {
    if is_canonical_rooted(path.as_bytes()) {
        return;
    }
    if !path.starts_with('/') {
        *path = canonpath(path);
        return;
    }
    let mut bytes = std::mem::take(path).into_bytes();
    let n = bytes.len();
    let (mut r, mut w) = (0usize, 0usize);
    while r < n {
        let e = bytes[r..]
            .iter()
            .position(|&b| b == b'/')
            .map_or(n, |p| r + p);
        match &bytes[r..e] {
            b"" | b"." => {}
            b".." => {
                if let Some(slash) = bytes[..w].iter().rposition(|&b| b == b'/') {
                    w = slash;
                }
            }
            _ => {
                // w <= r - 1 here: the byte at w is a consumed '/' or already
                // written output, never part of this segment.
                bytes[w] = b'/';
                bytes.copy_within(r..e, w + 1);
                w += 1 + (e - r);
            }
        }
        r = e + 1;
    }
    if w == 0 {
        bytes.clear();
        bytes.push(b'/');
        w = 1;
    }
    bytes.truncate(w);
    // Segments were moved whole, so the bytes are still the input's UTF-8.
    *path = String::from_utf8(bytes)
        .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned());
}

fn canonpath(path: &str) -> String {
    let mut out = String::with_capacity(path.len().max(1));
    for segment in path.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                if let Some(slash) = out.rfind('/') {
                    out.truncate(slash);
                }
            }
            s => {
                out.push('/');
                out.push_str(s);
            }
        }
    }
    if out.is_empty() {
        out.push('/');
    }
    out
}

/// uhttpd's `uh_path_lookup`: longest existing prefix wins, rest is PATH_INFO.
pub fn lookup(docroot: &str, url: &str, no_symlinks: bool, indexes: &[String]) -> Lookup {
    let (path_part, query) = match url.split_once('?') {
        Some((p, q)) => (
            p,
            if q.is_empty() {
                None
            } else {
                Some(q.to_owned())
            },
        ),
        None => (url, None),
    };
    // Unescaped paths already have the required UTF-8 representation. For
    // escaped bytes retain the same malformed-escape and lossy-UTF-8 rules.
    let bytes;
    let decoded = if path_part.contains('%') {
        let Some(decoded) = http::url_decode(path_part) else {
            return Lookup::NotFound;
        };
        bytes = decoded;
        String::from_utf8_lossy(&bytes)
    } else {
        Cow::Borrowed(path_part)
    };
    let trailing_slash = decoded.ends_with('/');
    let mut full = String::with_capacity(docroot.len() + decoded.len());
    full.push_str(docroot);
    full.push_str(&decoded);
    let mut found: Option<(String, String, fs::Metadata, bool)> = None;
    if !no_symlinks {
        // Nearly every request names an existing file: canonicalize the
        // whole path in place and lstat it once, allocating nothing more.
        // Only a miss rebuilds the original for the prefix walk below.
        canonpath_in_place(&mut full);
        match resolve_metadata(&full) {
            Ok((meta, is_symlink)) => {
                found = Some((std::mem::take(&mut full), String::new(), meta, is_symlink))
            }
            Err(_) => {
                full = String::with_capacity(docroot.len() + decoded.len());
                full.push_str(docroot);
                full.push_str(&decoded);
            }
        }
    }
    if found.is_none() {
        // Matches uhttpd file.c:85-86, 191-210 (uh_path_lookup): walk back across
        // '/' boundaries of the uncanonicalized decoded path, canonicalizing
        // each prefix and preserving the raw uncollapsed tail as PATH_INFO.
        let bytes = full.as_bytes();
        let mut i = bytes.len();
        loop {
            if i == bytes.len() || bytes[i] == b'/' {
                let candidate = if no_symlinks {
                    fs::canonicalize(&full[..i])
                        .ok()
                        .map(|p| p.to_string_lossy().into_owned())
                } else if i == bytes.len() {
                    // Already tried above.
                    None
                } else {
                    Some(canonpath(&full[..i]))
                };
                if let Some(candidate) = candidate {
                    if let Ok((meta, is_symlink)) = resolve_metadata(&candidate) {
                        found = Some((candidate, full[i..].to_owned(), meta, is_symlink));
                        break;
                    }
                }
            }
            if i == 0 {
                break;
            }
            i -= 1;
        }
    }
    let Some((phys, info, meta, is_symlink)) = found else {
        return Lookup::NotFound;
    };
    if !(phys == docroot
        || phys
            .strip_prefix(docroot)
            .is_some_and(|tail| tail.starts_with('/')))
    {
        return Lookup::NotFound;
    }
    let name_start = docroot.len();
    if meta.is_file() {
        return Lookup::Found(PathInfo {
            phys,
            name_start,
            dir_name: None,
            info: if info.is_empty() { None } else { Some(info) },
            query,
            meta,
            is_symlink,
        });
    }
    if !meta.is_dir() || !info.is_empty() {
        return Lookup::NotFound;
    }
    let name = &phys[name_start..];
    let dir_name = if name.ends_with('/') {
        name.to_owned()
    } else {
        format!("{name}/")
    };
    if !trailing_slash {
        let location = match &query {
            Some(q) => format!("{dir_name}?{q}"),
            None => dir_name,
        };
        return Lookup::Redirect(location);
    }
    for index in indexes {
        let candidate = format!("{phys}/{index}");
        if let Ok((m, idx_symlink)) = resolve_metadata(&candidate) {
            if m.is_file() {
                return Lookup::Found(PathInfo {
                    phys: candidate,
                    name_start,
                    dir_name: None,
                    info: None,
                    query,
                    meta: m,
                    is_symlink: idx_symlink,
                });
            }
        }
    }
    Lookup::Found(PathInfo {
        phys,
        name_start,
        dir_name: Some(dir_name),
        info: None,
        query,
        meta,
        is_symlink,
    })
}

#[inline]
fn ends_with_boundary_ci(path: &[u8], suffix: &[u8]) -> bool {
    path.len() > suffix.len()
        && matches!(path[path.len() - suffix.len() - 1], b'.' | b'/')
        && path[path.len() - suffix.len()..].eq_ignore_ascii_case(suffix)
}

pub fn mime_type(path: &str) -> &'static str {
    // Verbatim from uhttpd mimetypes.h (uh_mime_types), preserving exact
    // case-insensitive `.`/`/` boundary matching and compound suffix priority.
    let bytes = path.as_bytes();
    let Some(sep) = bytes.iter().rposition(|&b| b == b'.' || b == b'/') else {
        return "application/octet-stream";
    };
    let ext = &bytes[sep + 1..];
    let len = ext.len();
    if len == 0 || len > 8 {
        return "application/octet-stream";
    }
    let mut lower = [0u8; 8];
    for (dst, &src) in lower[..len].iter_mut().zip(ext.iter()) {
        *dst = src.to_ascii_lowercase();
    }
    match &lower[..len] {
        b"txt" | b"log" | b"readme" | b"cfg" | b"conf" => "text/plain",
        b"js" => "text/javascript",
        b"css" => "text/css",
        b"htm" | b"html" => "text/html",
        b"diff" | b"patch" => "text/x-patch",
        b"c" => "text/x-csrc",
        b"h" => "text/x-chdr",
        b"o" | b"ko" => "text/x-object",
        b"bmp" => "image/bmp",
        b"gif" => "image/gif",
        b"png" => "image/png",
        b"jpg" | b"jpeg" => "image/jpeg",
        b"svg" => "image/svg+xml",
        b"json" => "application/json",
        b"jsonp" => "application/javascript",
        b"zip" => "application/zip",
        b"pdf" => "application/pdf",
        b"xml" | b"xsl" => "application/xml",
        b"doc" => "application/msword",
        b"ppt" => "application/vnd.ms-powerpoint",
        b"xls" => "application/vnd.ms-excel",
        b"odt" => "application/vnd.oasis.opendocument.text",
        b"odp" => "application/vnd.oasis.opendocument.presentation",
        b"pl" => "application/x-perl",
        b"sh" => "application/x-shellscript",
        b"php" => "application/x-php",
        b"deb" => "application/x-deb",
        b"iso" => "application/x-cd-image",
        b"gz" => {
            if ends_with_boundary_ci(bytes, b"tar.gz") {
                "application/x-compressed-tar"
            } else {
                "application/x-gzip"
            }
        }
        b"tgz" => "application/x-compressed-tar",
        b"bz2" => {
            if ends_with_boundary_ci(bytes, b"tar.bz2") {
                "application/x-bzip-compressed-tar"
            } else {
                "application/x-bzip"
            }
        }
        b"tbz" => "application/x-bzip-compressed-tar",
        b"tar" => "application/x-tar",
        b"rar" => "application/x-rar-compressed",
        b"mp3" => "audio/mpeg",
        b"ogg" => "audio/x-vorbis+ogg",
        b"wav" => "audio/x-wav",
        b"aac" => "audio/aac",
        b"mpg" | b"mpeg" => "video/mpeg",
        b"avi" => "video/x-msvideo",
        b"mov" => "video/quicktime",
        b"mp4" => "video/mp4",
        b"pac" => "application/x-ns-proxy-autoconfig",
        b"dat" if ends_with_boundary_ci(bytes, b"wpad.dat") => "application/x-ns-proxy-autoconfig",
        b"appcache" | b"manifest" => "text/cache-manifest",
        _ => "application/octet-stream",
    }
}

/// OpenWrt 25.12.6 uses a symlink's immediate target name for MIME lookup.
/// Read only one link: following a chain would change the upstream behavior.
fn file_mime_type(path: &str) -> &'static str {
    #[cfg(target_os = "linux")]
    {
        let bytes = path.as_bytes();
        let mut cpath = [0u8; 256];
        if bytes.len() < cpath.len() && !bytes.contains(&0) {
            cpath[..bytes.len()].copy_from_slice(bytes);
            if let Ok(cstr) = std::ffi::CStr::from_bytes_with_nul(&cpath[..bytes.len() + 1]) {
                let mut target = [0u8; 256];
                match rustix::fs::readlinkat_raw(rustix::fs::CWD, cstr, &mut target) {
                    Ok(n) if n < target.len() => {
                        return mime_type(&String::from_utf8_lossy(&target[..n]));
                    }
                    Ok(_) => {}
                    Err(_) => return mime_type(path),
                }
            }
        }
    }
    match fs::read_link(path) {
        Ok(target) => mime_type(&target.to_string_lossy()),
        Err(_) => mime_type(path),
    }
}

#[cfg(test)]
mod tests {
    use super::{canonpath, mime_type};

    #[test]
    fn canonical_paths_preserve_root_and_segment_boundaries() {
        for (path, expected) in [
            ("", "/"),
            ("/", "/"),
            ("////", "/"),
            ("relative/file", "/relative/file"),
            ("/a//b/./c/", "/a/b/c"),
            ("/a/b/../c", "/a/c"),
            ("/../../a/../..", "/"),
            ("/doc/../doc-other/file", "/doc-other/file"),
            ("/a/.../.hidden", "/a/.../.hidden"),
            ("/目录/页面/../文件", "/目录/文件"),
        ] {
            assert_eq!(canonpath(path), expected, "{path}");
        }
    }

    #[test]
    fn in_place_canonpath_matches_canonpath_for_rooted_paths() {
        for path in [
            "/",
            "////",
            "/a//b/./c/",
            "/a/b/../c",
            "/../../a/../..",
            "/doc/../doc-other/file",
            "/a/.../.hidden",
            "/目录/页面/../文件",
            "/www/static.dat",
            "/www/./a/../b/c/..",
            "/..",
            "/a/..",
        ] {
            let mut rewritten = path.to_owned();
            super::canonpath_in_place(&mut rewritten);
            assert_eq!(rewritten, super::canonpath(path), "{path}");
        }
        let mut relative = "relative/file".to_owned();
        super::canonpath_in_place(&mut relative);
        assert_eq!(relative, "/relative/file");
    }

    #[test]
    fn reused_open_file_never_serves_a_replaced_or_rewritten_file() {
        use std::io::{Read as _, Write as _};
        let dir = std::env::temp_dir().join(format!("httpd-reuse-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let docroot = dir.to_str().unwrap().to_owned();
        std::fs::write(dir.join("f.txt"), b"first").unwrap();
        let body = |expect: &[u8]| {
            let super::Lookup::Found(pi) = super::lookup(&docroot, "/f.txt", false, &[]) else {
                panic!("lookup")
            };
            assert_eq!(pi.name(), "/f.txt");
            let opened = super::OpenFile::acquire(&pi, true).expect("open");
            let mut got = Vec::new();
            super::ReadAt {
                file: &opened.file,
                pos: 0,
            }
            .read_to_end(&mut got)
            .unwrap();
            opened.release(true);
            assert_eq!(got, expect);
        };
        body(b"first");
        body(b"first");
        // Same inode rewritten: ctime moves, the descriptor is replaced.
        std::thread::sleep(std::time::Duration::from_millis(20));
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .truncate(true)
            .open(dir.join("f.txt"))
            .unwrap();
        file.write_all(b"second, longer").unwrap();
        drop(file);
        body(b"second, longer");
        // Replaced by rename: different inode.
        std::fs::write(dir.join("g.txt"), b"third").unwrap();
        std::fs::rename(dir.join("g.txt"), dir.join("f.txt")).unwrap();
        body(b"third");
        // Not reusing leaves nothing behind for the thread.
        let super::Lookup::Found(pi) = super::lookup(&docroot, "/f.txt", false, &[]) else {
            panic!()
        };
        super::OpenFile::acquire(&pi, false).unwrap().release(false);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn open_readonly_reads_files_and_reports_missing_ones() {
        use std::io::Read;
        let dir = std::env::temp_dir().join(format!("httpd-open-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("f.txt");
        std::fs::write(&file, b"payload").unwrap();
        let mut text = String::new();
        super::open_readonly(&file)
            .unwrap()
            .read_to_string(&mut text)
            .unwrap();
        assert_eq!(text, "payload");
        assert_eq!(
            super::open_readonly(&dir.join("missing"))
                .unwrap_err()
                .kind(),
            std::io::ErrorKind::NotFound
        );
        // Past the stack buffer: the std fallback answers, with the same kind.
        let long = dir.join("a/".repeat(140)).join("f.txt");
        assert!(long.as_os_str().len() > 256);
        assert_eq!(
            super::open_readonly(&long).unwrap_err().kind(),
            std::io::ErrorKind::NotFound
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn mime_preserves_case_boundaries_and_compound_suffix_priority() {
        for (path, expected) in [
            ("/static.dat", "application/octet-stream"),
            ("/site.CSS", "text/css"),
            ("/目录/页面.HtMl", "text/html"),
            ("/README", "text/plain"),
            ("/readme.txt", "text/plain"),
            ("/archive.TAR.Gz", "application/x-compressed-tar"),
            ("/archive.gz", "application/x-gzip"),
            ("/archive.TAR.BZ2", "application/x-bzip-compressed-tar"),
            ("/archive.bz2", "application/x-bzip"),
            ("/WPAD.DAT", "application/x-ns-proxy-autoconfig"),
            ("/tar.gz", "application/x-compressed-tar"),
            ("/css", "text/css"),
            ("css", "application/octet-stream"),
            ("/mycss", "application/octet-stream"),
            ("/x.css/unknown", "application/octet-stream"),
            ("/x.css.", "application/octet-stream"),
            ("/é", "application/octet-stream"),
            ("", "application/octet-stream"),
        ] {
            assert_eq!(mime_type(path), expected, "{path}");
        }
    }

    #[test]
    fn symlink_mime_uses_the_immediate_target_name() {
        use std::os::unix::fs::symlink;
        struct Fixture(std::path::PathBuf);
        impl Drop for Fixture {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("httpd-mime-{}-{unique}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let fixture = Fixture(dir);
        let dir = &fixture.0;
        std::fs::write(dir.join("actual.css"), b"body {}").unwrap();
        symlink("actual.css", dir.join("alias.dat")).unwrap();
        symlink(dir.join("actual.css"), dir.join("absolute.dat")).unwrap();
        symlink("alias.dat", dir.join("chain.txt")).unwrap();
        for (name, expected) in [
            ("actual.css", "text/css"),
            ("alias.dat", "text/css"),
            ("absolute.dat", "text/css"),
            ("chain.txt", "application/octet-stream"),
        ] {
            let super::Lookup::Found(pi) =
                super::lookup(dir.to_str().unwrap(), &format!("/{name}"), false, &[])
            else {
                panic!("file lookup failed for {name}");
            };
            assert_eq!(super::file_mime_type(&pi.phys), expected, "{name}");
        }
    }

    #[test]
    fn path_lookup_prefix_scan_and_path_info_match_uhttpd() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct Fixture(std::path::PathBuf);
        impl Drop for Fixture {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let base = std::env::temp_dir().join(format!("httpd-pathinfo-{}-{id}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("www/cgi-bin")).unwrap();
        let fixture = Fixture(base);
        let base = std::fs::canonicalize(&fixture.0).unwrap();
        let docroot = base.join("www");
        let luci = docroot.join("cgi-bin/luci");
        std::fs::write(&luci, b"#!/bin/sh\n").unwrap();
        // Outside file to verify traversal cannot escape docroot even if present.
        std::fs::write(base.join("outside"), b"nope").unwrap();
        let docroot_str = docroot.to_str().unwrap();

        // 1) !no_symlinks: full-path canonpath resolves /cgi-bin/luci/a/.. directly.
        let super::Lookup::Found(pi) = super::lookup(docroot_str, "/cgi-bin/luci/a/..", false, &[])
        else {
            panic!("expected /cgi-bin/luci/a/.. to resolve");
        };
        assert_eq!(pi.phys, luci.to_str().unwrap());
        assert_eq!(pi.info, None);

        // 2) !no_symlinks with missing `a`: prefix scan falls back to /cgi-bin/luci.
        let super::Lookup::Found(pi) =
            super::lookup(docroot_str, "/cgi-bin/luci/a/b/..", false, &[])
        else {
            panic!("expected /cgi-bin/luci/a/b/.. to fall back");
        };
        assert_eq!(pi.phys, luci.to_str().unwrap());
        assert_eq!(pi.info.as_deref(), Some("/a/b/.."));

        // 3) Prefix folds to directory /cgi-bin with non-empty PATH_INFO "/admin" -> NotFound.
        assert!(matches!(
            super::lookup(docroot_str, "/cgi-bin/luci/%2e%2e/admin", false, &[]),
            super::Lookup::NotFound
        ));

        // 4) Traversal escaping docroot (both existing and missing target) -> NotFound.
        assert!(matches!(
            super::lookup(docroot_str, "/cgi-bin/luci/../../outside", false, &[]),
            super::Lookup::NotFound
        ));
        assert!(matches!(
            super::lookup(docroot_str, "/cgi-bin/luci/../../etc/passwd", false, &[]),
            super::Lookup::NotFound
        ));
        assert!(matches!(
            super::lookup(docroot_str, "/cgi-bin/luci/../../missing/sub", false, &[]),
            super::Lookup::NotFound
        ));

        // 5) no_symlinks = true (-S): realpath fallback keeps PATH_INFO tail intact.
        let super::Lookup::Found(pi) = super::lookup(docroot_str, "/cgi-bin/luci/extra", true, &[])
        else {
            panic!("expected /cgi-bin/luci/extra under -S");
        };
        assert_eq!(pi.phys, luci.to_str().unwrap());
        assert_eq!(pi.info.as_deref(), Some("/extra"));

        let super::Lookup::Found(pi) =
            super::lookup(docroot_str, "/cgi-bin/luci/missing/..", true, &[])
        else {
            panic!("expected /cgi-bin/luci/missing/.. under -S");
        };
        assert_eq!(pi.phys, luci.to_str().unwrap());
        assert_eq!(pi.info.as_deref(), Some("/missing/.."));
    }
}

/// Open a regular file for reading. musl's `open()` wrapper, which std's
/// `File::open` reaches through `open64`, follows every O_CLOEXEC open with a
/// second syscall, `fcntl(F_SETFD, FD_CLOEXEC)`, for kernels that predate the
/// flag; its `openat()` wrapper does not. That fcntl was one of the ten
/// syscalls every static response paid. Long paths fall back to std.
fn open_readonly(path: &Path) -> io::Result<fs::File> {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::ffi::OsStrExt;
        let bytes = path.as_os_str().as_bytes();
        let mut cpath = [0u8; 256];
        if bytes.len() < cpath.len() && !bytes.contains(&0) {
            cpath[..bytes.len()].copy_from_slice(bytes);
            let cpath = std::ffi::CStr::from_bytes_with_nul(&cpath[..bytes.len() + 1])
                .map_err(|_| io::ErrorKind::InvalidInput)?;
            let fd = rustix::fs::openat(
                rustix::fs::CWD,
                cpath,
                rustix::fs::OFlags::RDONLY | rustix::fs::OFlags::CLOEXEC,
                rustix::fs::Mode::empty(),
            )?;
            return Ok(fs::File::from(fd));
        }
    }
    fs::File::open(path)
}

/// The file a connection thread served last, kept open across requests.
/// `lookup` stats the path afresh every time; the descriptor is reused only
/// when that stat names exactly the object it was opened on -- same device,
/// inode and ctime -- so a replaced, rewritten, truncated, re-permissioned
/// or deleted-and-recreated file always reopens. Reuse saves the openat and
/// close a keep-alive client otherwise pays on every static response. The
/// entry dies with its thread, so idle and closed connections hold no file.
struct OpenFile {
    file: fs::File,
    dev: u64,
    ino: u64,
    ctime: (i64, i64),
}

thread_local! {
    static LAST_OPEN: RefCell<Option<OpenFile>> = const { RefCell::new(None) };
}

impl OpenFile {
    fn matches(&self, meta: &fs::Metadata) -> bool {
        self.dev == meta.dev()
            && self.ino == meta.ino()
            && self.ctime == (meta.ctime(), meta.ctime_nsec())
    }

    /// Reuse the thread's open file when it is the object `pi` names, else
    /// open it. The identity is recorded from the opened descriptor itself,
    /// so a file replaced between lookup's stat and the open is never
    /// mistaken for the one that was stat'ed.
    fn acquire(pi: &PathInfo, reuse: bool) -> Option<OpenFile> {
        if reuse {
            if let Some(last) = LAST_OPEN.with(|slot| slot.borrow_mut().take()) {
                if last.matches(&pi.meta) {
                    return Some(last);
                }
            }
        }
        let file = open_readonly(pi.path()).ok()?;
        let meta = file.metadata().ok()?;
        Some(OpenFile {
            file,
            dev: meta.dev(),
            ino: meta.ino(),
            ctime: (meta.ctime(), meta.ctime_nsec()),
        })
    }

    fn release(self, reuse: bool) {
        if reuse {
            LAST_OPEN.with(|slot| *slot.borrow_mut() = Some(self));
        }
    }
}

/// Positional reads leave the shared descriptor's offset alone, so a reused
/// file starts at zero for every response.
struct ReadAt<'a> {
    file: &'a fs::File,
    pos: u64,
}

impl Read for ReadAt<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.file.read_at(buf, self.pos)?;
        self.pos += n as u64;
        Ok(n)
    }
}

fn etag(meta: &fs::Metadata) -> String {
    format!("\"{:x}-{:x}-{:x}\"", meta.ino(), meta.size(), meta.mtime())
}

fn ok_headers<W: Write>(resp: &mut Response<W>, meta: Option<&fs::Metadata>) -> io::Result<()> {
    if let Some(meta) = meta {
        resp.header(
            "ETag",
            format_args!("\"{:x}-{:x}-{:x}\"", meta.ino(), meta.size(), meta.mtime()),
        )?;
        resp.header("Last-Modified", http::HttpDate(meta.mtime()))?;
    }
    resp.header("Date", http::HttpDate(http::now_unix()))
}

fn tag_matches(header: &str, tag: &str) -> bool {
    header
        .split([' ', ','])
        .filter(|t| !t.is_empty())
        .any(|t| t == "*" || t == tag)
}

/// Returns false when a precondition response was already sent.
fn preconditions<W: Write>(
    request: &Request,
    resp: &mut Response<W>,
    meta: &fs::Metadata,
) -> io::Result<bool> {
    // uhttpd parses If-Modified-Since / If-Unmodified-Since with strptime
    // "%a, %d %b %Y %H:%M:%S %Z"; musl rejects %Z, so on the target both
    // headers never match. Mirror that: only the ETag preconditions apply.
    let _ = http::parse_http_date;
    let mut if_match = None;
    let mut if_range = false;
    let mut if_none_match = None;
    for (k, v) in &request.headers {
        if k.as_bytes().starts_with(b"if-") {
            match k.as_ref() {
                "if-match" if if_match.is_none() => if_match = Some(v.as_str()),
                "if-range" => if_range = true,
                "if-none-match" if if_none_match.is_none() => if_none_match = Some(v.as_str()),
                _ => {}
            }
        }
    }
    if if_match.is_none() && !if_range && if_none_match.is_none() {
        return Ok(true);
    }
    if let Some(h) = if_match {
        if !tag_matches(h, &etag(meta)) {
            resp.status(412, "Precondition Failed")?;
            resp.end_headers()?;
            resp.finish()?;
            return Ok(false);
        }
    }
    // uh_file_if_range: any If-Range header is answered with 412, the value
    // is never compared (uhttpd does not implement ranges).
    if if_range {
        resp.status(412, "Precondition Failed")?;
        resp.end_headers()?;
        resp.finish()?;
        return Ok(false);
    }
    if let Some(h) = if_none_match {
        if tag_matches(h, &etag(meta)) {
            if matches!(request.method, Method::Get | Method::Head) {
                resp.status(304, "Not Modified")?;
                ok_headers(resp, Some(meta))?;
            } else {
                resp.status(412, "Precondition Failed")?;
            }
            resp.end_headers()?;
            resp.finish()?;
            return Ok(false);
        }
    }
    Ok(true)
}

pub enum Served {
    Complete,
    Forbidden,
}

/// A forbidden file has not written a response yet: the caller may dispatch
/// the configured error handler with REDIRECT_STATUS=403.
pub fn serve<W: http::Sink>(
    request: &Request,
    resp: &mut Response<W>,
    pi: &PathInfo,
    no_dirlists: bool,
    charset: &str,
    reuse_open: bool,
) -> io::Result<Served> {
    if !matches!(
        request.method,
        Method::Get | Method::Post | Method::Head | Method::Options
    ) {
        resp.status(405, "Method Not Allowed")?;
        resp.end_headers()?;
        resp.finish()?;
        return Ok(Served::Complete);
    }
    if pi.meta.permissions().mode() & 0o004 == 0 {
        return Ok(Served::Forbidden);
    }
    if pi.meta.is_file() {
        let Some(opened) = OpenFile::acquire(pi, reuse_open) else {
            return Ok(Served::Forbidden);
        };
        resp.disable_chunked();
        if !preconditions(request, resp, &pi.meta)? {
            opened.release(reuse_open);
            return Ok(Served::Complete);
        }
        let mime = if pi.is_symlink {
            file_mime_type(&pi.phys)
        } else {
            mime_type(&pi.phys)
        };
        resp.write_static_ok_headers(
            pi.meta.ino(),
            pi.meta.size(),
            pi.meta.mtime(),
            http::now_unix(),
            mime,
        )?;
        let mut body = ReadAt {
            file: &opened.file,
            pos: 0,
        };
        let copied = resp.copy_unchunked(&mut body, pi.meta.size());
        opened.release(reuse_open);
        copied?;
        resp.finish()?;
        return Ok(Served::Complete);
    }
    if pi.meta.is_dir() {
        if no_dirlists {
            return Ok(Served::Forbidden);
        }
        dirlist(resp, pi, charset)?;
        return Ok(Served::Complete);
    }
    Ok(Served::Forbidden)
}

/// uh_client_error gives up on keep-alive when the request declared a body the
/// handler never read, because the unread suffix would be parsed as the next
/// request (client.c:157-164). Note the order: uh_http_header has already
/// written the `Connection` header by then, so the response still advertises
/// Keep-Alive and only the connection is dropped afterwards.
fn client_error<W: Write>(
    resp: &mut Response<W>,
    request: &Request,
    code: u16,
    summary: &str,
    detail: &str,
) -> io::Result<()> {
    resp.error(code, summary, Some(detail))?;
    if request.transfer_chunked || request.content_length.is_some_and(|n| n > 0) {
        resp.force_close();
    }
    Ok(())
}

/// file.c:715-719 / cgi.c:79-83. `url` is the request target as sent, not the
/// resolved path: uhttpd escapes what the client asked for, query included.
pub fn forbidden<W: Write>(resp: &mut Response<W>, request: &Request, url: &str) -> io::Result<()> {
    client_error(
        resp,
        request,
        403,
        "Forbidden",
        &format!(
            "You don't have permission to access {} on this server.",
            http::html_escape(url)
        ),
    )
}

/// file.c:1002-1005, same rule for the request target.
pub fn not_found<W: Write>(resp: &mut Response<W>, request: &Request, url: &str) -> io::Result<()> {
    client_error(
        resp,
        request,
        404,
        "Not Found",
        &format!(
            "The requested URL {} was not found on this server.",
            http::html_escape(url)
        ),
    )
}

fn dirlist<W: Write>(resp: &mut Response<W>, pi: &PathInfo, charset: &str) -> io::Result<()> {
    let escaped = http::html_escape(pi.name());
    resp.status(200, "OK")?;
    ok_headers(resp, None)?;
    resp.header("Content-Type", format!("text/html; charset={charset}"))?;
    resp.end_headers()?;
    resp.body(format!("<html><head><title>Index of {escaped}</title></head><body><h1>Index of {escaped}</h1><hr /><ol>").as_bytes())?;
    // (name, is_dir from d_type without following symlinks, stat following)
    let mut entries: Vec<(String, bool, fs::Metadata)> = Vec::new();
    if let Ok(read) = fs::read_dir(pi.path()) {
        for entry in read.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
            if let Ok(meta) = fs::metadata(entry.path()) {
                entries.push((name, is_dir, meta));
            }
        }
    }
    if let Ok(parent) = fs::metadata(pi.path().join("..")) {
        entries.push(("..".to_owned(), true, parent));
    }
    entries.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    for (name, is_dir, meta) in entries {
        let required = if is_dir { 0o001 } else { 0o004 };
        if meta.permissions().mode() & required == 0 {
            continue;
        }
        let escaped_name = http::html_escape(&name);
        let modified = http::http_date(meta.mtime());
        if is_dir {
            resp.body(format!(
                "<li><strong><a href='{escaped}{escaped_name}/'>{escaped_name}</a>/</strong><br /><small>modified: {modified}<br />directory - {:.2} kbyte<br /><br /></small></li>",
                meta.size() as f64 / 1024.0
            ).as_bytes())?;
        } else {
            resp.body(format!(
                "<li><strong><a href='{escaped}{escaped_name}'>{escaped_name}</a></strong><br /><small>modified: {modified}<br />{} - {:.2} kbyte<br /><br /></small></li>",
                file_mime_type(&format!("{}/{name}", pi.phys)),
                meta.size() as f64 / 1024.0
            ).as_bytes())?;
        }
    }
    resp.body(b"</ol><hr /></body></html>")?;
    resp.finish()
}
