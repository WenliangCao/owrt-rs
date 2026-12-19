//! ubusd's first authorization layer: `/usr/share/acl.d/*.json`.
//!
//! Two rules from the C implementation that are easy to get wrong and are
//! reproduced verbatim here: root (uid 0) bypasses every check, and a `user`
//! or `group` name that does not resolve maps to id 0 rather than "no match".

use crate::obj::strmatch_len;
use owrt_ubus::json::{self, Json};
use owrt_ubus::BlobBuf;
use std::io;
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Permission<T> {
    Publish,
    Subscribe,
    Access(T),
    Listen,
    Send,
}

/// Requests carry exactly one method only for ACCESS. The stored side
/// carries that category's grants instead, never a second action flag.
pub type AclType<'a> = Permission<&'a [u8]>;

struct Access {
    methods: Box<[Box<str>]>,
    private: Option<Json>,
}

/// A file selects exactly one identity. The numeric ID used to match the
/// peer and the original name returned by ACL query must stay together.
enum Principal {
    User { uid: u32, name: Box<str> },
    Group { gid: u32, name: Box<str> },
}

pub struct AclEntry {
    /// Object pattern with any trailing `*` stripped.
    key: Box<[u8]>,
    partial: bool,
    principal: Rc<Principal>,
    grant: Permission<Access>,
}

#[derive(Default)]
pub struct Acl {
    /// Sorted by key so the monotonic match-length scan is valid; equal keys
    /// keep insertion order, matching an avl tree with duplicates allowed.
    entries: Vec<AclEntry>,
    /// Count of leading entries whose key is empty (global `*` rules).
    empty_end: usize,
    pub seq: u32,
}

/// What a client's credentials look like to the ACL layer.
pub struct Cred<'a> {
    pub uid: u32,
    pub gid: u32,
    pub extra_gid: &'a [u32],
}

/// Pre-narrowed ACL view for checking all methods of one object path.
pub enum AccessMatcher<'a> {
    AllowAll,
    DenyAll,
    Filtered {
        global: &'a [AclEntry],
        tail: &'a [AclEntry],
        cred: &'a Cred<'a>,
        obj: &'a [u8],
    },
}

impl AccessMatcher<'_> {
    #[inline]
    pub fn allow_all(&self) -> bool {
        matches!(self, Self::AllowAll)
    }

    #[inline]
    pub fn allow_method(&self, method: &[u8]) -> bool {
        let Self::Filtered {
            global,
            tail,
            cred,
            obj,
        } = *self
        else {
            return matches!(self, Self::AllowAll);
        };
        let mut match_len = 0usize;
        for e in global.iter().chain(tail.iter()) {
            let Some(matches) = e.matches_path(obj, &mut match_len) else {
                return false;
            };
            if matches && e.matches_cred(cred) {
                if let Permission::Access(grant) = &e.grant {
                    if grant.methods.iter().any(|name| {
                        let name = crate::obj::cstr_bytes(name.as_bytes());
                        name == b"*" || name == method
                    }) {
                        return true;
                    }
                }
            }
        }
        false
    }
}

impl Acl {
    /// Pre-compute the candidate ACL ranges for `obj` once so multi-method
    /// object lookup doesn't repeat the binary search per method.
    pub fn access_matcher<'a>(
        &'a self,
        cred: Option<&'a Cred<'a>>,
        obj: &'a [u8],
    ) -> AccessMatcher<'a> {
        let Some(cred) = cred else {
            return AccessMatcher::AllowAll;
        };
        if cred.uid == 0 {
            return AccessMatcher::AllowAll;
        }
        if self.entries.is_empty() {
            return AccessMatcher::DenyAll;
        }
        let tail = match obj.first() {
            Some(&first) => {
                let rest = &self.entries[self.empty_end..];
                let start = rest.partition_point(|e| e.key[0] < first);
                let end = start + rest[start..].partition_point(|e| e.key[0] == first);
                &rest[start..end]
            }
            None => &[][..],
        };
        AccessMatcher::Filtered {
            global: &self.entries[..self.empty_end],
            tail,
            cred,
            obj,
        }
    }

    /// `ubusd_acl_check`: 0 means allowed. `None` for `cred` is the internal
    /// caller, which is always allowed. `None` for `obj` is an object without
    /// a path -- the event/acl/monitor system objects and anonymous subscriber
    /// objects -- and is allowed for every caller: ubusd_acl.c:108
    /// `if (!cl || !cl->uid || !obj) return 0;`. The system objects then apply
    /// their own checks (SEND/LISTEN on the event id, root-only for monitor).
    pub fn check(&self, cred: Option<&Cred>, obj: Option<&[u8]>, requested: AclType<'_>) -> bool {
        let Some(cred) = cred else { return true };
        if cred.uid == 0 {
            return true;
        }
        let Some(obj) = obj else { return true };
        if self.entries.is_empty() {
            return false;
        }
        let check_entry = |e: &AclEntry| -> bool {
            if !e.matches_cred(cred) {
                return false;
            }
            match (&e.grant, requested) {
                (Permission::Subscribe, AclType::Subscribe)
                | (Permission::Publish, AclType::Publish)
                | (Permission::Listen, AclType::Listen)
                | (Permission::Send, AclType::Send) => true,
                (Permission::Access(grant), AclType::Access(method)) => {
                    grant.methods.iter().any(|name| {
                        // C strcmp stops at NUL, including in a JSON wildcard.
                        let name = crate::obj::cstr_bytes(name.as_bytes());
                        name == b"*" || name == method
                    })
                }
                _ => false,
            }
        };
        let mut match_len = 0usize;
        for e in &self.entries[..self.empty_end] {
            let Some(matches) = e.matches_path(obj, &mut match_len) else {
                return false;
            };
            if matches && check_entry(e) {
                return true;
            }
        }
        let Some(&first) = obj.first() else {
            return false;
        };
        let rest = &self.entries[self.empty_end..];
        let start = rest.partition_point(|e| e.key[0] < first);
        for e in &rest[start..] {
            if e.key[0] != first {
                break;
            }
            let Some(matches) = e.matches_path(obj, &mut match_len) else {
                break;
            };
            if matches && check_entry(e) {
                return true;
            }
        }
        false
    }

    /// Entries carrying a private `acl` table that match `path` -- the payload
    /// of the `acl` object's `query` method.
    fn private_for<'a>(&'a self, path: &'a [u8]) -> impl Iterator<Item = (&'a AclEntry, &'a Json)> {
        let mut match_len = 0;
        let tail = match path.first() {
            Some(&first) => {
                let rest = &self.entries[self.empty_end..];
                let start = rest.partition_point(|e| e.key[0] < first);
                let end = start + rest[start..].partition_point(|e| e.key[0] == first);
                &rest[start..end]
            }
            None => &[][..],
        };
        self.entries[..self.empty_end]
            .iter()
            .chain(tail.iter())
            .filter_map(|e| {
                let Permission::Access(grant) = &e.grant else {
                    return None;
                };
                Some((e, grant.private.as_ref()?))
            })
            // As in ubusd_reply_add, only private entries advance the scan.
            .map_while(move |(e, private)| {
                let matches = e.matches_path(path, &mut match_len)?;
                Some(matches.then_some((e, private)))
            })
            .flatten()
    }

    /// Append only the query rows for one path. Caller selects the
    /// querying client's own objects and supplies the enclosing array.
    pub fn append_query_entries(&self, b: &mut BlobBuf, path: &[u8]) {
        for (entry, priv_acl) in self.private_for(path) {
            let t = b.msg_open_table("");
            b.msg_string_bytes("obj", path);
            let (field, name) = entry.principal_field();
            b.msg_string(field, name);
            // the C daemon stores the file's blobmsg form and echoes it,
            // so the `acl` table has blobmsg_add_json_element's types
            owrt_ubus::convert::json_to_fields(b, "acl", priv_acl);
            b.msg_close(t);
        }
    }

    /// Reload every `*.json` under `dir`. Files that are not regular, not owned
    /// by root, or group/other-writable or other-executable are skipped with a
    /// message, as in the C loader; a parse failure skips just that file.
    ///
    /// Returns false, leaving the table and `seq` untouched, when there is
    /// nothing to load: `ubusd_acl_load` returns before `vlist_update` when
    /// `glob("<dir>/*.json")` fails (missing or empty directory), so a HUP
    /// during a transient empty acl.d does not strip every daemon of its
    /// permissions and sends no `ubus.acl.sequence` event.
    pub fn load(&mut self, dir: &str) -> bool {
        let files = acl_files(dir);
        if files.is_empty() {
            return false;
        }

        let mut entries = Vec::new();
        for path in &files {
            match load_file(path) {
                Ok(mut es) => entries.append(&mut es),
                Err(e) => eprintln!("ubusd: {path}: {e}"),
            }
        }
        entries.sort_by(|a, b| a.key.cmp(&b.key));
        self.empty_end = entries.partition_point(|e| e.key.is_empty());
        self.entries = entries;
        self.seq = self.seq.wrapping_add(1);
        true
    }
}

/// What `glob("<dir>/*.json")` returns: the sorted `*.json` entries, minus
/// dotfiles, which `*` never matches without GLOB_PERIOD.
fn acl_files(dir: &str) -> Vec<String> {
    let mut files: Vec<String> = match std::fs::read_dir(dir) {
        Ok(rd) => rd
            .filter_map(|e| e.ok())
            .filter(|e| {
                let name = e.file_name();
                let name = name.to_string_lossy();
                name.ends_with(".json") && !name.starts_with('.')
            })
            .map(|e| e.path().to_string_lossy().into_owned())
            .collect(),
        Err(_) => Vec::new(),
    };
    files.sort();
    files
}

impl AclEntry {
    /// In a sorted scan, a decreasing common prefix means no subsequent
    /// entry can match. Return None to stop, not just to skip this entry.
    fn matches_path(&self, path: &[u8], matched: &mut usize) -> Option<bool> {
        let (full, cur) = strmatch_len(path, &self.key);
        if cur < *matched {
            return None;
        }
        *matched = cur;
        Some(full || (self.partial && cur == self.key.len()))
    }

    fn matches_cred(&self, cred: &Cred) -> bool {
        match self.principal.as_ref() {
            Principal::User { uid, .. } => cred.uid == *uid,
            Principal::Group { gid, .. } => cred.gid == *gid || cred.extra_gid.contains(gid),
        }
    }

    fn principal_field(&self) -> (&'static str, &str) {
        match self.principal.as_ref() {
            Principal::User { name, .. } => ("user", name),
            Principal::Group { name, .. } => ("group", name),
        }
    }
}

fn load_file(path: &str) -> io::Result<Vec<AclEntry>> {
    let st = crate::sys::stat_of(path)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "stat failed"))?;
    if st.mode & crate::sys::S_IFMT != crate::sys::S_IFREG {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a regular file",
        ));
    }
    if st.uid != 0 || st.gid != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "wrong owner",
        ));
    }
    if st.mode & (crate::sys::S_IWOTH | crate::sys::S_IWGRP | crate::sys::S_IXOTH) != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "wrong permissions",
        ));
    }

    let text = std::fs::read_to_string(path)?;
    parse_document(&text, crate::sys::user_id, crate::sys::group_id)
}

/// Only load_file may install content from disk, after verifying metadata.
/// Keep the document projection independent of NSS and the filesystem.
pub(crate) fn parse_document(
    text: &str,
    user_id: fn(&str) -> Option<u32>,
    group_id: fn(&str) -> Option<u32>,
) -> io::Result<Vec<AclEntry>> {
    let doc = json::parse(text).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;

    // `user` wins over `group`; a file with neither is ignored entirely.
    let principal = Rc::new(if let Some(name) = doc.get("user").and_then(Json::as_str) {
        Principal::User {
            uid: user_id(name).unwrap_or(0),
            name: name.into(),
        }
    } else if let Some(name) = doc.get("group").and_then(Json::as_str) {
        Principal::Group {
            gid: group_id(name).unwrap_or(0),
            name: name.into(),
        }
    } else {
        return Ok(Vec::new());
    });

    let mut out = Vec::new();
    let mut push = |obj: &str, grant| {
        if obj.is_empty() {
            return;
        }
        let prefix = obj.strip_suffix('*');
        out.push(AclEntry {
            key: prefix.unwrap_or(obj).as_bytes().into(),
            partial: prefix.is_some(),
            principal: Rc::clone(&principal),
            grant,
        });
    };

    if let Some(Json::Object(access)) = doc.get("access") {
        for (name, spec) in access {
            let methods = spec.get("methods").and_then(Json::as_array);
            let tags = spec.get("tags").and_then(Json::as_array);
            let private = spec.get("acl").filter(|v| matches!(v, Json::Object(_)));
            if methods.is_none() && tags.is_none() && private.is_none() {
                continue;
            }
            // Pre-size the slice of method handles to avoid a shrink on
            // common one- and two-method grants.
            let methods = methods.unwrap_or_default();
            let mut names = Vec::with_capacity(methods.len());
            names.extend(
                methods
                    .iter()
                    .filter_map(Json::as_str)
                    .map(Box::<str>::from),
            );
            push(
                name,
                Permission::Access(Access {
                    methods: names.into_boxed_slice(),
                    private: private.cloned(),
                }),
            );
        }
    }

    let mut list = |field: &str, grant: fn() -> Permission<Access>| {
        if let Some(items) = doc.get(field).and_then(Json::as_array) {
            for name in items.iter().filter_map(Json::as_str) {
                push(name, grant());
            }
        }
    };
    list("subscribe", || Permission::Subscribe);
    list("publish", || Permission::Publish);
    list("listen", || Permission::Listen);
    list("send", || Permission::Send);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(documents: &[&str]) -> Acl {
        let mut entries = Vec::new();
        for doc in documents {
            entries.extend(
                parse_document(
                    doc,
                    |u| match u {
                        "alice" => Some(123),
                        "dnsmasq" => Some(453),
                        "network" => Some(101),
                        _ => None,
                    },
                    |g| (g == "staff").then_some(42),
                )
                .unwrap(),
            );
        }
        entries.sort_by(|a, b| a.key.cmp(&b.key));
        let empty_end = entries.partition_point(|e| e.key.is_empty());
        Acl {
            entries,
            empty_end,
            seq: 13,
        }
    }

    impl Acl {
        #[cfg(target_os = "linux")]
        pub(crate) fn query_fixture() -> Self {
            table(&[
                r#"{"group":"staff","access":{"service.b":{"acl":{"read":false}}}}"#,
                r#"{"user":"alice","publish":["service.a"],"access":{"service.*":{"acl":{"read":true}}}}"#,
            ])
        }

        pub(crate) fn send_group_fixture() -> Self {
            table(&[r#"{"group":"staff","send":["group.event"]}"#])
        }
    }

    #[test]
    fn method_grants_use_c_string_names() {
        let a = table(&[r#"{"user":"alice","access":{
            "named":{"methods":["ping\u0000suffix"]},
            "wild":{"methods":["*\u0000suffix"]},
            "other":{"methods":["safe\u0000ping"]},
            "empty":{"methods":["\u0000suffix"]}
        }}"#]);
        let cred = Cred {
            uid: 123,
            gid: 7,
            extra_gid: &[],
        };
        for (path, method, allowed) in [
            ("named", &b"ping"[..], true),
            ("wild", b"other", true),
            ("other", b"ping", false),
            ("empty", b"", true),
        ] {
            assert_eq!(
                a.check(Some(&cred), Some(path.as_bytes()), AclType::Access(method)),
                allowed,
                "{path}"
            );
        }
    }

    #[test]
    fn each_document_grant_is_specific_to_its_principal_operation_and_path() {
        let a = table(&[r#"{"user":"alice","group":"staff",
            "access":{"hotplug.dhcp":{"methods":["call"]}},
            "publish":["dnsmasq","hostapd.*"],"subscribe":["radio"],
            "listen":["state.*"],"send":["update"]}"#]);
        let alice = Cred {
            uid: 123,
            gid: 7,
            extra_gid: &[],
        };
        // user takes precedence over group, so another staff member does not match.
        let staff = Cred {
            uid: 101,
            gid: 42,
            extra_gid: &[],
        };
        let root = Cred {
            uid: 0,
            gid: 7,
            extra_gid: &[],
        };
        let empty = Acl::default();
        assert!(empty.check(Some(&root), Some(b"anything"), AclType::Publish));
        assert!(empty.check(None, Some(b"ubus.object.add"), AclType::Send));
        for (path, allowed) in [
            ("hotplug.dhcp", Some(AclType::Access(b"call"))),
            ("dnsmasq", Some(AclType::Publish)),
            ("dnsmasq.dns", None),
            ("hostapd.wlan0", Some(AclType::Publish)),
            ("hostapd", None),
            ("radio", Some(AclType::Subscribe)),
            ("state.changed", Some(AclType::Listen)),
            ("update", Some(AclType::Send)),
            ("none", None),
        ] {
            let path = Some(path.as_bytes());
            for op in [
                AclType::Publish,
                AclType::Subscribe,
                AclType::Listen,
                AclType::Send,
                AclType::Access(b"call"),
            ] {
                assert_eq!(a.check(Some(&alice), path, op), Some(op) == allowed);
                assert!(!a.check(Some(&staff), path, op));
                assert!(a.check(Some(&root), path, op));
                assert!(a.check(None, path, op));
            }
        }
        assert!(!a.check(
            Some(&alice),
            Some(b"hotplug.dhcp"),
            AclType::Access(b"other")
        ));
    }

    #[test]
    fn group_membership_includes_primary_and_supplementary_and_preserves_zero_fallback() {
        let a = table(&[
            r#"{"group":"staff","publish":["log"]}"#,
            r#"{"group":"missing","publish":["other"]}"#,
            r#"{"publish":["ignored"]}"#,
        ]);
        assert_eq!(a.entries.len(), 2);
        for (gid, extra_gid, staff, fallback) in [
            (42, &[][..], true, false),
            (7, &[42], true, false),
            (7, &[0, 42], true, true),
            (0, &[], false, true),
            (7, &[], false, false),
        ] {
            let c = Cred {
                uid: 101,
                gid,
                extra_gid,
            };
            assert_eq!(a.check(Some(&c), Some(b"log"), AclType::Publish), staff);
            assert_eq!(
                a.check(Some(&c), Some(b"other"), AclType::Publish),
                fallback
            );
        }
    }

    #[test]
    fn private_tables_keep_document_order_and_do_not_grant_a_method() {
        let a = table(&[
            r#"{"user":"alice","access":{"service":{"tags":[],"acl":{"read":true}}}}"#,
            r#"{"group":"staff","access":{"service":{"acl":{"read":false}}}}"#,
        ]);
        let c = Cred {
            uid: 123,
            gid: 42,
            extra_gid: &[],
        };
        assert!(!a.check(Some(&c), Some(b"service"), AclType::Access(b"read")));
        let private: Vec<_> = a
            .private_for(b"service")
            .map(|(_, acl)| acl.to_compact())
            .collect();
        assert_eq!(private, [r#"{"read":true}"#, r#"{"read":false}"#]);
    }

    // ubusd_acl.c:108 `!obj -> return 0`: an object without a path (the
    // event/acl/monitor system objects, anonymous subscriber objects) passes
    // the ACCESS check for any uid, whatever the table holds. hostapd runs as
    // `network` and reaches the event object's own SEND check only this way.
    #[test]
    fn pathless_object_bypasses_the_table_like_c() {
        let a = table(&[r#"{"user":"network","send":["bss.*"]}"#]);
        let network = Cred {
            uid: 101,
            gid: 101,
            extra_gid: &[],
        };
        for method in [&b"send"[..], b"register", b"query", b"add"] {
            assert!(a.check(Some(&network), None, AclType::Access(method)));
        }
        let empty = Acl::default();
        assert!(empty.check(Some(&network), None, AclType::Access(b"send")));
        // an empty path is a real path, not the absence of one
        assert!(!empty.check(Some(&network), Some(b""), AclType::Access(b"send")));
        // the SEND check that follows in ubusd_send_event still applies to the id
        assert!(!empty.check(Some(&network), Some(b"bss.add"), AclType::Send));
        assert!(a.check(Some(&network), Some(b"bss.add"), AclType::Send));
    }

    // No filename match keeps the old generation; matching a name but
    // rejecting every file still replaces the table (ubusd_acl_load).
    #[test]
    fn reload_distinguishes_an_empty_glob_from_an_empty_replacement() {
        let mut a = table(&[r#"{"user":"dnsmasq","publish":["dnsmasq"]}"#]);
        a.seq = u32::MAX;
        let dir = std::env::temp_dir().join(format!("owrt-empty-acl-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("notes.txt"), "not an acl file").unwrap();
        assert!(!a.load(dir.to_str().unwrap()));
        std::fs::remove_dir_all(&dir).unwrap();
        let dnsmasq = Cred {
            uid: 453,
            gid: 453,
            extra_gid: &[],
        };
        assert!(a.check(Some(&dnsmasq), Some(b"dnsmasq"), AclType::Publish));
        assert_eq!(a.seq, u32::MAX);
        assert!(!a.load(dir.to_str().unwrap()));
        assert!(a.check(Some(&dnsmasq), Some(b"dnsmasq"), AclType::Publish));
        assert_eq!(a.seq, u32::MAX);

        std::fs::create_dir(&dir).unwrap();
        // Not a regular file. This exercises the metadata gate without
        // requiring a privileged owner or looking up any host accounts.
        std::fs::create_dir(dir.join("ignored.json")).unwrap();
        assert!(a.load(dir.to_str().unwrap()));
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(a.seq, 0);
        assert!(!a.check(Some(&dnsmasq), Some(b"dnsmasq"), AclType::Publish));
    }

    // glob("*.json") never matches dotfiles; the loader must not either.
    #[test]
    fn dotfiles_are_not_acl_files() {
        let dir = std::env::temp_dir().join(format!("owrt-dot-acl-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join(".hidden.json"), "{}").unwrap();
        std::fs::write(dir.join("b.json"), "{}").unwrap();
        std::fs::write(dir.join("a.json"), "{}").unwrap();
        std::fs::write(dir.join("c.json.bak"), "{}").unwrap();
        let files = acl_files(dir.to_str().unwrap());
        std::fs::remove_dir_all(&dir).unwrap();
        let names: Vec<&str> = files
            .iter()
            .map(|p| p.rsplit('/').next().unwrap())
            .collect();
        assert_eq!(names, ["a.json", "b.json"]);
    }
}
