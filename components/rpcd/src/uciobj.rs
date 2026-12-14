//! rpcd uci.c port on top of `owrt_uci` (contract C7). Each ubus call gets a
//! fresh uci context whose delta path is set the way `rpc_uci_set_savedir`
//! does; `ctx.err` tracking mirrors the C cursor. Mutations retain errors
//! across cleanup so failed writes cannot be reported as successful.

use crate::session::{arg, arg_sid, arg_str, Reply};
use crate::Ctx;
use owrt_ubus::blob::{self, Field, MsgType};
use owrt_ubus::{status, BlobBuf, Connection};
use owrt_uci::model::{LOOKUP_COMPLETE, LOOKUP_EXTENDED};
use owrt_uci::{delta, file, ops, Cmd, Context, Error, OptionValue, Ptr};
use std::fs;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::time::{Duration, Instant};

pub const RUN_DIR: &str = crate::session::RUN_DIR;
pub const SNAPSHOT_FILES: &str = "/var/run/rpcd-rs/snapshot-files/";
pub const SNAPSHOT_DELTA: &str = "/var/run/rpcd-rs/snapshot-delta/";
pub const UCI_DIR: &str = "/etc/config/";
pub const APPLY_TIMEOUT: i32 = 60;

/// Pending rollback state (`apply_sid` lives in the session store; the timer here).
#[derive(Default)]
pub struct Apply {
    pub deadline: Option<Instant>,
    rollback_in_progress: bool,
    // Membership comes from a successful backup, never a later directory scan.
    rollback_files: Vec<String>,
    pending_events: std::collections::BTreeSet<String>,
    last_event: Option<String>,
    pub event_retry: Option<Instant>,
}

pub fn signature() -> Vec<(&'static str, Vec<(&'static str, MsgType)>)> {
    use MsgType::*;
    let get = vec![
        ("config", String),
        ("section", String),
        ("option", String),
        ("type", String),
        ("match", Table),
        ("ubus_rpc_session", String),
    ];
    vec![
        ("configs", vec![]),
        ("get", get.clone()),
        ("state", get),
        (
            "add",
            vec![
                ("config", String),
                ("type", String),
                ("name", String),
                ("values", Table),
                ("ubus_rpc_session", String),
            ],
        ),
        (
            "set",
            vec![
                ("config", String),
                ("section", String),
                ("type", String),
                ("match", Table),
                ("values", Table),
                ("ubus_rpc_session", String),
            ],
        ),
        (
            "delete",
            vec![
                ("config", String),
                ("section", String),
                ("type", String),
                ("match", Table),
                ("option", String),
                ("options", Array),
                ("ubus_rpc_session", String),
            ],
        ),
        (
            "rename",
            vec![
                ("config", String),
                ("section", String),
                ("option", String),
                ("name", String),
                ("ubus_rpc_session", String),
            ],
        ),
        (
            "order",
            vec![
                ("config", String),
                ("sections", Array),
                ("ubus_rpc_session", String),
            ],
        ),
        (
            "changes",
            vec![("config", String), ("ubus_rpc_session", String)],
        ),
        (
            "revert",
            vec![("config", String), ("ubus_rpc_session", String)],
        ),
        (
            "commit",
            vec![("config", String), ("ubus_rpc_session", String)],
        ),
        (
            "apply",
            vec![
                ("rollback", Int8),
                ("timeout", Int32),
                ("ubus_rpc_session", String),
            ],
        ),
        ("confirm", vec![("ubus_rpc_session", String)]),
        ("rollback", vec![("ubus_rpc_session", String)]),
        ("reload_config", vec![]),
    ]
}

// ------------------------------------------------------------ helpers

/// rpc_uci_verify_str
fn verify_str(name: &str, mut extended: bool, ty: bool) -> bool {
    let b = name.as_bytes();
    if b.is_empty() {
        return false;
    }
    if extended && b[0] != b'@' {
        extended = false;
    }
    let mut i = if extended { 1 } else { 0 };
    while i < b.len() {
        let c = b[i];
        if !c.is_ascii_alphanumeric() && c != b'_' && ((!ty && !extended) || c != b'-') {
            break;
        }
        i += 1;
    }
    if extended {
        if b.get(i) != Some(&b'[') {
            return false;
        }
        i += 1;
        // strtol(++c, &e, 10): optional whitespace/sign then digits
        let start = i;
        let mut j = i;
        while j < b.len() && b[j].is_ascii_whitespace() {
            j += 1;
        }
        if j < b.len() && (b[j] == b'-' || b[j] == b'+') {
            j += 1;
        }
        let d0 = j;
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
        let e = if j > d0 { j } else { start };
        return e > start && b.get(e) == Some(&b']') && e + 1 == b.len();
    }
    i == b.len()
}
fn verify_name(s: &str) -> bool {
    verify_str(s, false, false)
}
fn verify_type(s: &str) -> bool {
    verify_str(s, false, true)
}
fn verify_section(s: &str) -> bool {
    verify_str(s, true, false)
}

/// Record a libuci call result the way UCI_HANDLE_ERR / the error path do.
macro_rules! tr {
    ($ctx:expr, $e:expr) => {{
        let r = $e;
        $ctx.err = r.as_ref().err().copied();
        r
    }};
}

/// rpc_uci_status
fn uci_status(ctx: &Context) -> i32 {
    uci_error(ctx.err)
}

fn uci_error(error: Option<Error>) -> i32 {
    match error {
        None => status::OK,
        Some(Error::Inval) => status::INVALID_ARGUMENT,
        Some(Error::NotFound) => status::NOT_FOUND,
        Some(_) => status::UNKNOWN_ERROR,
    }
}

/// rpc_uci_replace_savedir: drop every delta path, then uci_set_savedir(path).
fn replace_savedir(ctx: &mut Context, path: Option<&str>) {
    ctx.delta_path.clear();
    if let Some(p) = path {
        delta::set_savedir(ctx, p);
    }
}

/// rpc_uci_set_savedir
fn set_savedir(ctx: &mut Context, sessions: &crate::session::Store, sid: Option<&str>) {
    match sid {
        None => replace_savedir(ctx, Some("/tmp/.uci")),
        // ACL checks reject an unknown session. Prevent any interim delta write.
        Some(sid) => replace_savedir(
            ctx,
            Some(sessions.savedir(sid).as_deref().unwrap_or("/dev/null")),
        ),
    }
}

fn read_access(rctx: &Ctx, ctx: &mut Context, sid: Option<&str>, config: &str) -> bool {
    set_savedir(ctx, &rctx.sessions.borrow(), sid);
    match sid {
        None => true,
        Some(sid) => rctx
            .sessions
            .borrow_mut()
            .access(sid, "uci", config, "read"),
    }
}

fn write_access(rctx: &Ctx, ctx: &mut Context, sid: Option<&str>, config: &str) -> bool {
    set_savedir(ctx, &rctx.sessions.borrow(), sid);
    match sid {
        None => true,
        Some(sid) => rctx
            .sessions
            .borrow_mut()
            .access(sid, "uci", config, "write"),
    }
}

/// rpc_uci_format_blob
fn format_blob(v: &Field) -> Option<String> {
    match v.ty {
        t if t == MsgType::String as u32 => v.as_str().map(str::to_owned),
        t if t == MsgType::Int64 as u32 => {
            Some(u64::from_be_bytes(v.data.get(..8)?.try_into().ok()?).to_string())
        }
        t if t == MsgType::Int32 as u32 => {
            Some(u32::from_be_bytes(v.data.get(..4)?.try_into().ok()?).to_string())
        }
        t if t == MsgType::Int16 as u32 => {
            Some(u16::from_be_bytes(v.data.get(..2)?.try_into().ok()?).to_string())
        }
        t if t == MsgType::Int8 as u32 => {
            Some(if *v.data.first()? != 0 { "1" } else { "0" }.to_owned())
        }
        _ => None,
    }
}

/// rpc_uci_lookup
fn lookup(ctx: &mut Context, ptr: &mut Ptr) -> owrt_uci::Result<()> {
    let mut l = ptr.clone();
    if l.s.is_none() && l.section.as_deref().is_some_and(|s| s.starts_with('@')) {
        l.flags |= LOOKUP_EXTENDED;
    }
    let r = tr!(ctx, ops::lookup_ptr(ctx, &mut l, None, true));
    if r.is_ok() {
        *ptr = l;
    }
    r
}

/// rpc_uci_match_option
fn match_option(o: &OptionValue, cmp: &str) -> bool {
    match o {
        OptionValue::List(items) => items.iter().any(|e| e.as_slice() == cmp.as_bytes()),
        OptionValue::Str(s) => s
            .split(|&b| b == b' ' || b == b'\t')
            .filter(|t| !t.is_empty())
            .any(|t| t == cmp.as_bytes()),
    }
}

/// rpc_uci_match_section
fn match_section(s: &owrt_uci::Section, ty: Option<&str>, matches: Option<&[u8]>) -> bool {
    if let Some(t) = ty {
        if s.ty != t {
            return false;
        }
    }
    let Some(matches) = matches else { return true };
    let mut matched = false;
    let mut empty = true;
    for cur in blob::fields(matches) {
        let Some(cmp) = format_blob(&cur) else {
            continue;
        };
        for o in &s.options {
            if o.name != cur.name {
                continue;
            }
            if !match_option(&o.value, &cmp) {
                return false;
            }
            matched = true;
        }
        empty = false;
    }
    empty || matched
}

fn dump_option(b: &mut BlobBuf, o: &OptionValue, name: &str) {
    match o {
        OptionValue::Str(s) => {
            b.msg_string_bytes(name, s);
        }
        OptionValue::List(items) => {
            let c = b.msg_open_array(name);
            for e in items {
                b.msg_string_bytes("", e);
            }
            b.msg_close(c);
        }
    }
}

fn dump_section(b: &mut BlobBuf, s: &owrt_uci::Section, name: &str, index: i32) {
    let c = b.msg_open_table(name);
    b.msg_bool(".anonymous", s.anonymous);
    b.msg_string(".type", &s.ty);
    b.msg_string(".name", &s.name);
    if index >= 0 {
        b.msg_u32(".index", index as u32);
    }
    for o in &s.options {
        dump_option(b, &o.value, &o.name);
    }
    b.msg_close(c);
}

fn dump_package(
    b: &mut BlobBuf,
    p: &owrt_uci::Package,
    name: &str,
    ty: Option<&str>,
    matches: Option<&[u8]>,
) {
    let c = b.msg_open_table(name);
    for (i, s) in p.sections.iter().enumerate() {
        if !match_section(s, ty, matches) {
            continue;
        }
        dump_section(b, s, &s.name, i as i32);
    }
    b.msg_close(c);
}

// Whole-package dumps visit every section, so size their Blob once. This is
// only an allocation hint: oversized replies retain normal BlobBuf growth.
fn package_reply_capacity(p: &owrt_uci::Package) -> usize {
    fn header(name: &str) -> usize {
        4 + blob::pad4(3 + name.len())
    }
    fn string(name: &str, len: usize) -> usize {
        header(name) + blob::pad4(len + 1)
    }
    let mut size = 4 + header("values");
    for s in &p.sections {
        size += header(&s.name)
            + header(".anonymous")
            + 4
            + string(".type", s.ty.len())
            + string(".name", s.name.len())
            + header(".index")
            + 4;
        for o in &s.options {
            size += match &o.value {
                OptionValue::Str(value) => string(&o.name, value.len()),
                OptionValue::List(values) => {
                    header(&o.name) + values.iter().map(|v| string("", v.len())).sum::<usize>()
                }
            };
        }
        // Avoid reserving an unbounded estimate before serialization.
        if size >= 64 * 1024 {
            return 64 * 1024;
        }
    }
    size
}

fn code(c: i32) -> Reply {
    Reply::empty(c)
}
fn with(c: i32, d: Vec<u8>) -> Reply {
    Reply::one(c, d)
}

fn field_data<'a>(raw: &'a [u8], name: &str, ty: MsgType) -> Option<&'a [u8]> {
    arg(raw, name, ty).map(|f| f.data)
}

// ------------------------------------------------------------ methods

fn get_common(rctx: &Ctx, raw: &[u8], use_state: bool) -> Reply {
    let Some(config) = arg_str(raw, "config") else {
        return code(status::INVALID_ARGUMENT);
    };
    let sid = arg_sid(raw);
    let mut ctx = Context::new();
    if !read_access(rctx, &mut ctx, sid, config) {
        return code(status::PERMISSION_DENIED);
    }
    let mut ptr = Ptr {
        package: Some(config.to_owned()),
        ..Ptr::default()
    };
    if use_state {
        delta::set_savedir(&mut ctx, "/var/state");
    }
    let Ok(pidx) = tr!(
        ctx,
        file::load_cached(&mut ctx, config, &mut rctx.uci_read_cache.borrow_mut())
    ) else {
        return code(uci_status(&ctx));
    };
    if let Some(section) = arg_str(raw, "section") {
        ptr.section = Some(section.to_owned());
        if let Some(option) = arg_str(raw, "option") {
            ptr.option = Some(option.to_owned());
        }
    }
    let mut result = Reply::empty(0);
    if lookup(&mut ctx, &mut ptr).is_ok() && ptr.flags & LOOKUP_COMPLETE != 0 {
        let p = &ctx.root[pidx];
        let (ty, matches) = if ptr.s.is_none() {
            (
                arg_str(raw, "type"),
                field_data(raw, "match", MsgType::Table),
            )
        } else {
            (None, None)
        };
        let capacity = if ptr.s.is_none() && ty.is_none() && matches.is_none() {
            package_reply_capacity(p)
        } else {
            256
        };
        let mut b = BlobBuf::with_capacity(capacity);
        match (ptr.s, ptr.o) {
            (None, _) => dump_package(&mut b, p, "values", ty, matches),
            (Some(s), None) => dump_section(&mut b, &p.sections[s], "values", -1),
            (Some(s), Some(o)) => dump_option(&mut b, &p.sections[s].options[o].value, "value"),
        }
        result = Reply::blob(0, b);
    }
    // out: uci_unload resets the cursor error before rpc_uci_status()
    rctx.uci_read_cache
        .borrow_mut()
        .recycle(ctx.root.remove(pidx));
    ctx.err = None;
    result.code = uci_status(&ctx);
    result
}

fn add(rctx: &Ctx, raw: &[u8]) -> Reply {
    let (Some(config), Some(ty)) = (arg_str(raw, "config"), arg_str(raw, "type")) else {
        return code(status::INVALID_ARGUMENT);
    };
    let sid = arg_sid(raw);
    let mut ctx = Context::new();
    if !write_access(rctx, &mut ctx, sid, config) {
        return code(status::PERMISSION_DENIED);
    }
    if !verify_type(ty) {
        return code(status::INVALID_ARGUMENT);
    }
    let name = arg_str(raw, "name");
    if let Some(n) = name {
        if !verify_name(n) {
            return code(status::INVALID_ARGUMENT);
        }
    }
    let mut ptr = Ptr {
        package: Some(config.to_owned()),
        ..Ptr::default()
    };
    let Ok(pidx) = tr!(ctx, file::load(&mut ctx, config)) else {
        return code(uci_status(&ctx));
    };
    let mut err = 0;
    'body: {
        if let Some(n) = name {
            ptr.section = Some(n.to_owned());
            ptr.value = Some(ty.as_bytes().to_vec());
            ptr.option = None;
            if lookup(&mut ctx, &mut ptr).is_err() {
                break 'body;
            }
            if tr!(ctx, ops::set(&mut ctx, &mut ptr, false)).is_err() {
                break 'body;
            }
        } else {
            match tr!(ctx, ops::add_section(&mut ctx, pidx, ty, false)) {
                Ok(sidx) => ptr.section = Some(ctx.root[pidx].sections[sidx].name.clone()),
                Err(_) => break 'body,
            }
        }
        if let Some(values) = field_data(raw, "values", MsgType::Table) {
            for cur in blob::fields(values) {
                ptr.flags = 0;
                ptr.o = None;
                ptr.option = Some(cur.name.to_owned());
                if !verify_name(cur.name) {
                    if err == 0 {
                        err = status::INVALID_ARGUMENT;
                    }
                    continue;
                }
                if lookup(&mut ctx, &mut ptr).is_err() || ptr.s.is_none() {
                    if err == 0 {
                        err = status::NOT_FOUND;
                    }
                    continue;
                }
                if cur.ty == MsgType::Array as u32 {
                    for elem in cur.children() {
                        match format_blob(&elem) {
                            None => {
                                if err == 0 {
                                    err = status::INVALID_ARGUMENT;
                                }
                            }
                            Some(v) => {
                                ptr.value = Some(v.into_bytes());
                                let _ = tr!(ctx, ops::add_list(&mut ctx, &mut ptr, false));
                            }
                        }
                    }
                } else {
                    match format_blob(&cur) {
                        None => {
                            if err == 0 {
                                err = status::INVALID_ARGUMENT;
                            }
                        }
                        Some(v) => {
                            ptr.value = Some(v.into_bytes());
                            let _ = tr!(ctx, ops::set(&mut ctx, &mut ptr, false));
                        }
                    }
                }
            }
        }
        if err == 0 {
            let _ = tr!(ctx, delta::save(&mut ctx, pidx));
            let mut b = BlobBuf::new();
            b.msg_string("section", ptr.section.as_deref().unwrap_or(""));
            ctx.unload(pidx);
            return with(uci_status(&ctx), b.into_payload());
        }
    }
    ctx.unload(pidx);
    code(if err != 0 { err } else { uci_status(&ctx) })
}

/// rpc_uci_merge_set
fn merge_set(ctx: &mut Context, opt: &Field, ptr: &mut Ptr) -> i32 {
    ptr.flags = 0;
    ptr.o = None;
    ptr.option = Some(opt.name.to_owned());
    ptr.value = None;
    if !verify_name(opt.name) {
        return status::INVALID_ARGUMENT;
    }
    if lookup(ctx, ptr).is_err() || ptr.s.is_none() {
        return status::NOT_FOUND;
    }
    if opt.ty == MsgType::Array as u32 {
        if ptr.o.is_some() {
            let _ = tr!(ctx, ops::delete(ctx, ptr, false));
            ptr.flags = 0;
        }
        let mut rv = status::INVALID_ARGUMENT;
        for cur in opt.children() {
            let Some(v) = format_blob(&cur) else { continue };
            ptr.value = Some(v.into_bytes());
            let _ = tr!(ctx, ops::add_list(ctx, ptr, false));
            rv = 0;
        }
        return rv;
    }
    let existing_list = match (ptr.p, ptr.s, ptr.o) {
        (Some(p), Some(s), Some(o)) => matches!(
            ctx.root[p].sections[s].options[o].value,
            OptionValue::List(_)
        ),
        _ => false,
    };
    if existing_list {
        let _ = tr!(ctx, ops::delete(ctx, ptr, false));
        ptr.flags = 0;
        let Some(v) = format_blob(opt) else {
            return status::INVALID_ARGUMENT;
        };
        ptr.value = Some(v.into_bytes());
        let _ = tr!(ctx, ops::set(ctx, ptr, false));
    } else {
        let Some(v) = format_blob(opt) else {
            return status::INVALID_ARGUMENT;
        };
        let same = match (ptr.p, ptr.s, ptr.o) {
            (Some(p), Some(s), Some(o)) => match &ctx.root[p].sections[s].options[o].value {
                OptionValue::Str(cur) => cur.as_slice() == v.as_bytes(),
                OptionValue::List(_) => false,
            },
            _ => false,
        };
        ptr.value = Some(v.into_bytes());
        if !same {
            let _ = tr!(ctx, ops::set(ctx, ptr, false));
        }
    }
    0
}

fn set(rctx: &Ctx, raw: &[u8]) -> Reply {
    let config = arg_str(raw, "config");
    let values = field_data(raw, "values", MsgType::Table);
    let section = arg_str(raw, "section");
    let ty = arg_str(raw, "type");
    let matches = field_data(raw, "match", MsgType::Table);
    let (Some(config), Some(values)) = (config, values) else {
        return code(status::INVALID_ARGUMENT);
    };
    if section.is_none() && ty.is_none() && matches.is_none() {
        return code(status::INVALID_ARGUMENT);
    }
    let sid = arg_sid(raw);
    let mut ctx = Context::new();
    if !write_access(rctx, &mut ctx, sid, config) {
        return code(status::PERMISSION_DENIED);
    }
    if let Some(s) = section {
        if !verify_section(s) {
            return code(status::INVALID_ARGUMENT);
        }
    }
    let mut ptr = Ptr {
        package: Some(config.to_owned()),
        ..Ptr::default()
    };
    let Ok(pidx) = tr!(ctx, file::load(&mut ctx, config)) else {
        return code(uci_status(&ctx));
    };
    let mut err = 0;
    if let Some(s) = section {
        ptr.section = Some(s.to_owned());
        for cur in blob::fields(values) {
            let rv = merge_set(&mut ctx, &cur, &mut ptr);
            if rv != 0 {
                err = rv;
            }
        }
    } else {
        let names: Vec<(String, bool)> = ctx.root[pidx]
            .sections
            .iter()
            .map(|s| (s.name.clone(), match_section(s, ty, matches)))
            .collect();
        for (name, ok) in names {
            if !ok {
                continue;
            }
            ptr.s = None;
            ptr.section = Some(name);
            for cur in blob::fields(values) {
                let rv = merge_set(&mut ctx, &cur, &mut ptr);
                if rv != 0 {
                    err = rv;
                }
            }
        }
    }
    if err == 0 && ptr.s.is_none() {
        err = status::NOT_FOUND;
    }
    if err == 0 {
        let _ = tr!(ctx, delta::save(&mut ctx, pidx));
    }
    ctx.unload(pidx);
    code(if err != 0 { err } else { uci_status(&ctx) })
}

/// rpc_uci_merge_delete; `opt` is the "options" array or the "option" string.
fn merge_delete(ctx: &mut Context, opt: Option<&Field>, ptr: &mut Ptr) -> i32 {
    if lookup(ctx, ptr).is_err() || ptr.s.is_none() {
        return status::NOT_FOUND;
    }
    let Some(opt) = opt else {
        ptr.o = None;
        ptr.option = None;
        let _ = tr!(ctx, ops::delete(ctx, ptr, false));
        return 0;
    };
    if opt.ty == MsgType::Array as u32 {
        let mut rv = status::NOT_FOUND;
        for cur in opt.children() {
            if cur.ty != MsgType::String as u32 {
                continue;
            }
            let Some(name) = cur.as_str() else { continue };
            ptr.o = None;
            ptr.option = Some(name.to_owned());
            if lookup(ctx, ptr).is_err() || ptr.o.is_none() {
                continue;
            }
            let _ = tr!(ctx, ops::delete(ctx, ptr, false));
            ptr.flags = 0;
            rv = 0;
        }
        return rv;
    }
    if opt.ty == MsgType::String as u32 {
        ptr.o = None;
        ptr.option = opt.as_str().map(str::to_owned);
        if lookup(ctx, ptr).is_err() || ptr.o.is_none() {
            return status::NOT_FOUND;
        }
        let _ = tr!(ctx, ops::delete(ctx, ptr, false));
        return 0;
    }
    status::INVALID_ARGUMENT
}

fn delete(rctx: &Ctx, raw: &[u8]) -> Reply {
    let Some(config) = arg_str(raw, "config") else {
        return code(status::INVALID_ARGUMENT);
    };
    let section = arg_str(raw, "section");
    let ty = arg_str(raw, "type");
    let matches = field_data(raw, "match", MsgType::Table);
    if section.is_none() && ty.is_none() && matches.is_none() {
        return code(status::INVALID_ARGUMENT);
    }
    let sid = arg_sid(raw);
    let mut ctx = Context::new();
    if !write_access(rctx, &mut ctx, sid, config) {
        return code(status::PERMISSION_DENIED);
    }
    if let Some(t) = ty {
        if !verify_type(t) {
            return code(status::INVALID_ARGUMENT);
        }
    }
    if let Some(s) = section {
        if !verify_section(s) {
            return code(status::INVALID_ARGUMENT);
        }
    }
    let options = arg(raw, "options", MsgType::Array);
    let option = arg(raw, "option", MsgType::String);
    let opt = options.as_ref().or(option.as_ref());
    let mut ptr = Ptr {
        package: Some(config.to_owned()),
        ..Ptr::default()
    };
    let Ok(pidx) = tr!(ctx, file::load(&mut ctx, config)) else {
        return code(uci_status(&ctx));
    };
    let mut err = 0;
    if let Some(s) = section {
        ptr.section = Some(s.to_owned());
        err = merge_delete(&mut ctx, opt, &mut ptr);
    } else {
        let names: Vec<(String, bool)> = ctx.root[pidx]
            .sections
            .iter()
            .map(|s| (s.name.clone(), match_section(s, ty, matches)))
            .collect();
        for (name, ok) in names {
            if !ok {
                continue;
            }
            ptr.s = None;
            ptr.section = Some(name);
            err = merge_delete(&mut ctx, opt, &mut ptr);
        }
        if err == 0 && ptr.section.is_none() {
            err = status::NOT_FOUND;
        }
    }
    if err == 0 {
        let _ = tr!(ctx, delta::save(&mut ctx, pidx));
    }
    ctx.unload(pidx);
    code(if err != 0 { err } else { uci_status(&ctx) })
}

fn rename(rctx: &Ctx, raw: &[u8]) -> Reply {
    let (Some(config), Some(section), Some(name)) = (
        arg_str(raw, "config"),
        arg_str(raw, "section"),
        arg_str(raw, "name"),
    ) else {
        return code(status::INVALID_ARGUMENT);
    };
    let sid = arg_sid(raw);
    let mut ctx = Context::new();
    if !write_access(rctx, &mut ctx, sid, config) {
        return code(status::PERMISSION_DENIED);
    }
    if !verify_name(name) {
        return code(status::INVALID_ARGUMENT);
    }
    let mut ptr = Ptr {
        package: Some(config.to_owned()),
        section: Some(section.to_owned()),
        value: Some(name.as_bytes().to_vec()),
        option: arg_str(raw, "option").map(str::to_owned),
        ..Ptr::default()
    };
    let Ok(pidx) = tr!(ctx, file::load(&mut ctx, config)) else {
        return code(uci_status(&ctx));
    };
    'body: {
        if tr!(ctx, ops::lookup_ptr(&mut ctx, &mut ptr, None, true)).is_err() {
            break 'body;
        }
        if (ptr.option.is_some() && ptr.o.is_none()) || ptr.s.is_none() {
            ctx.err = Some(Error::NotFound);
            break 'body;
        }
        if tr!(ctx, ops::rename(&mut ctx, &mut ptr, false)).is_err() {
            break 'body;
        }
        let _ = tr!(ctx, delta::save(&mut ctx, pidx));
    }
    ctx.unload(pidx);
    code(uci_status(&ctx))
}

fn order(rctx: &Ctx, raw: &[u8]) -> Reply {
    let (Some(config), Some(sections)) = (
        arg_str(raw, "config"),
        field_data(raw, "sections", MsgType::Array),
    ) else {
        return code(status::INVALID_ARGUMENT);
    };
    let sid = arg_sid(raw);
    let mut ctx = Context::new();
    if !write_access(rctx, &mut ctx, sid, config) {
        return code(status::PERMISSION_DENIED);
    }
    let mut ptr = Ptr {
        package: Some(config.to_owned()),
        ..Ptr::default()
    };
    let Ok(pidx) = tr!(ctx, file::load(&mut ctx, config)) else {
        return code(uci_status(&ctx));
    };
    let mut err = 0;
    let mut i: i32 = 0;
    for cur in blob::fields(sections) {
        if cur.ty != MsgType::String as u32 {
            if err == 0 {
                err = status::INVALID_ARGUMENT;
            }
            continue;
        }
        ptr.s = None;
        ptr.section = cur.as_str().map(str::to_owned);
        if tr!(ctx, ops::lookup_ptr(&mut ctx, &mut ptr, None, true)).is_err() || ptr.s.is_none() {
            if err == 0 {
                err = status::NOT_FOUND;
            }
            continue;
        }
        let sidx = ptr.s.unwrap();
        let _ = tr!(ctx, ops::reorder_section(&mut ctx, pidx, sidx, i, false));
        i += 1;
    }
    if err == 0 {
        let _ = tr!(ctx, delta::save(&mut ctx, pidx));
    }
    ctx.unload(pidx);
    code(if err != 0 { err } else { uci_status(&ctx) })
}

/// rpc_uci_dump_change
fn dump_change(b: &mut BlobBuf, d: &owrt_uci::Delta) {
    let ty = match d.cmd {
        Cmd::Reorder => "order",
        Cmd::Remove => "remove",
        Cmd::Rename => "rename",
        Cmd::Add => "add",
        Cmd::ListAdd => "list-add",
        Cmd::ListDel => "list-del",
        Cmd::Change => "set",
    };
    let c = b.msg_open_array("");
    b.msg_string("", ty);
    b.msg_string("", &d.section);
    if let Some(name) = &d.option {
        b.msg_string("", name);
    }
    if let Some(v) = &d.value {
        if d.cmd == Cmd::Reorder {
            b.msg_u32("", strtoul10(&String::from_utf8_lossy(v)) as u32);
        } else {
            b.msg_string("", &String::from_utf8_lossy(v));
        }
    }
    b.msg_close(c);
}

/// strtoul(s, NULL, 10) (unsigned long, saturating on overflow like glibc/musl)
fn strtoul10(s: &str) -> u64 {
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() && b[i].is_ascii_whitespace() {
        i += 1;
    }
    let mut neg = false;
    if i < b.len() && (b[i] == b'-' || b[i] == b'+') {
        neg = b[i] == b'-';
        i += 1;
    }
    let mut v: u64 = 0;
    let mut overflow = false;
    while i < b.len() && b[i].is_ascii_digit() {
        match v
            .checked_mul(10)
            .and_then(|x| x.checked_add((b[i] - b'0') as u64))
        {
            Some(x) => v = x,
            None => overflow = true,
        }
        i += 1;
    }
    if overflow {
        return u64::MAX;
    }
    if neg {
        v.wrapping_neg()
    } else {
        v
    }
}

fn changes(rctx: &Ctx, raw: &[u8]) -> Reply {
    let sid = arg_sid(raw);
    let mut ctx = Context::new();
    if let Some(config) = arg_str(raw, "config") {
        if !read_access(rctx, &mut ctx, sid, config) {
            return code(status::PERMISSION_DENIED);
        }
        let Ok(pidx) = tr!(ctx, file::load(&mut ctx, config)) else {
            return code(uci_status(&ctx));
        };
        let mut b = BlobBuf::new();
        let c = b.msg_open_array("changes");
        for d in &ctx.root[pidx].saved_delta {
            dump_change(&mut b, d);
        }
        b.msg_close(c);
        ctx.unload(pidx);
        ctx.err = None;
        return with(uci_status(&ctx), b.into_payload());
    }
    set_savedir(&mut ctx, &rctx.sessions.borrow(), sid);
    let Ok(configs) = tr!(ctx, file::list_config_files(&ctx)) else {
        return code(uci_status(&ctx));
    };
    let mut b = BlobBuf::new();
    let c = b.msg_open_table("changes");
    for name in &configs {
        if let Some(sid) = sid {
            if !rctx.sessions.borrow_mut().access(sid, "uci", name, "read") {
                continue;
            }
        }
        let Ok(pidx) = tr!(ctx, file::load(&mut ctx, name)) else {
            continue;
        };
        if !ctx.root[pidx].saved_delta.is_empty() {
            let d = b.msg_open_array(name);
            for delta in &ctx.root[pidx].saved_delta {
                dump_change(&mut b, delta);
            }
            b.msg_close(d);
        }
        ctx.unload(pidx);
        ctx.err = None;
    }
    b.msg_close(c);
    with(0, b.into_payload())
}

/// rpc_uci_trigger_event: `service event {type: config.change, data:{package}}`
fn send_event(conn: &mut Connection, config: &str) -> bool {
    let Ok(id) = conn.lookup_id("service", 1000) else {
        return false;
    };
    let mut b = BlobBuf::new();
    b.msg_string("type", "config.change");
    let c = b.msg_open_table("data");
    b.msg_string("package", config);
    b.msg_close(c);
    conn.invoke_status(id, "event", b.payload(), 1000)
        .is_ok_and(|r| r.status == 0)
}

fn trigger_event(rctx: &Ctx, conn: Option<&mut Connection>, config: &str) {
    let sent = conn.is_some_and(|conn| send_event(conn, config));
    let mut apply = rctx.apply.borrow_mut();
    if sent {
        apply.pending_events.remove(config);
    } else {
        apply.pending_events.insert(config.to_owned());
    }
    if apply.pending_events.is_empty() {
        apply.event_retry = None;
    } else if apply.event_retry.is_none() {
        apply.event_retry = Some(Instant::now() + Duration::from_secs(1));
    }
}

/// Retry at most one failed notification per tick. The files are already
/// committed/restored; procd needs the current package, not an old payload.
pub fn retry_event(rctx: &Ctx, conn: &mut Connection) {
    let config = {
        let mut apply = rctx.apply.borrow_mut();
        if !apply.event_retry.is_some_and(|at| at <= Instant::now()) {
            return;
        }
        let next = apply
            .last_event
            .as_ref()
            .and_then(|last| {
                apply
                    .pending_events
                    .range((
                        std::ops::Bound::Excluded(last.clone()),
                        std::ops::Bound::Unbounded,
                    ))
                    .next()
            })
            .or_else(|| apply.pending_events.first())
            .cloned();
        apply.last_event = next.clone();
        apply.event_retry = Some(Instant::now() + Duration::from_secs(1));
        next
    };
    if let Some(config) = config {
        trigger_event(rctx, Some(conn), &config);
    }
}

fn revert_commit(rctx: &Ctx, conn: &mut Connection, raw: &[u8], commit: bool) -> Reply {
    if rctx.sessions.borrow().apply_sid.is_some() {
        return code(status::PERMISSION_DENIED);
    }
    let Some(config) = arg_str(raw, "config") else {
        return code(status::INVALID_ARGUMENT);
    };
    let sid = arg_sid(raw);
    let mut ctx = Context::new();
    if !write_access(rctx, &mut ctx, sid, config) {
        return code(status::PERMISSION_DENIED);
    }
    if commit {
        apply_config(rctx, &mut ctx, Some(conn), config);
    } else {
        let mut ptr = Ptr {
            package: Some(config.to_owned()),
            ..Ptr::default()
        };
        if tr!(ctx, ops::lookup_ptr(&mut ctx, &mut ptr, None, true)).is_ok() {
            if let Some(pidx) = ptr.p {
                let _ = tr!(ctx, delta::revert(&mut ctx, &mut ptr));
                ctx.unload(pidx);
            }
        }
    }
    code(uci_status(&ctx))
}

fn configs() -> Reply {
    match file::list_config_files_in(owrt_uci::context::CONFDIR) {
        Ok(list) => {
            let mut b = BlobBuf::with_capacity(256);
            let c = b.msg_open_array("configs");
            for name in &list {
                b.msg_string("", name);
            }
            b.msg_close(c);
            with(status::OK, b.into_payload())
        }
        Err(error) => code(uci_error(Some(error))),
    }
}

/// rpc_uci_purge_dir: unlink the regular files in `path`, then rmdir it.
pub fn purge_dir(path: &str) {
    let Ok(m) = fs::metadata(path) else { return };
    if !m.is_dir() {
        return;
    }
    if let Ok(rd) = fs::read_dir(path) {
        for e in rd.flatten() {
            let p = e.path();
            if fs::metadata(&p).map(|m| m.is_file()).unwrap_or(false) {
                let _ = fs::remove_file(&p);
            }
        }
        let _ = fs::remove_dir(path);
    }
}

/// rpc_uci_purge_savedirs: glob(RUN_DIR/uci-*) at startup.
pub fn purge_savedirs() {
    let Ok(rd) = fs::read_dir(RUN_DIR) else {
        return;
    };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with("uci-") {
            purge_dir(&format!("{RUN_DIR}/{name}"));
        }
    }
}

/// A direct event can take a service from A to B without a scan. If the
/// next CLI commit restores A, its hash alone cannot reveal that transition.
/// Coalesce writes until the scanner claims the marker, never on bus retries.
fn mark_for_scan(run: &str, config: &str) -> std::io::Result<()> {
    if !verify_type(config) {
        return Ok(());
    }
    let dir = std::path::Path::new(run).join("reload-pending");
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)?;
    fs::File::create_new(dir.join(config))
        .map(|_| ())
        .or_else(|e| {
            if e.kind() == std::io::ErrorKind::AlreadyExists {
                Ok(())
            } else {
                Err(e)
            }
        })
}

fn published(rctx: &Ctx, conn: Option<&mut Connection>, config: &str, changed: bool) {
    if changed {
        if let Err(e) = mark_for_scan(rctx.sessions.borrow().run_dir(), config) {
            // The commit is final. Do not suppress direct delivery or undo a
            // successful rollback because the supplementary handoff failed.
            eprintln!("rpcd-rs: cannot record pending configuration event: {e}");
        }
    }
    trigger_event(rctx, conn, config);
}

fn apply_config(rctx: &Ctx, ctx: &mut Context, conn: Option<&mut Connection>, config: &str) {
    if let Ok(pidx) = tr!(ctx, file::load(ctx, config)) {
        let committed = tr!(ctx, file::commit(ctx, pidx, false)).is_ok();
        // commit reloads the locked file and replays only the actual draft.
        let changed = committed && !ctx.root[pidx].saved_delta.is_empty();
        ctx.unload(pidx);
        if committed {
            published(rctx, conn, config, changed);
        }
    }
}

/// Keep the current file intact until the complete snapshot has been written.
fn restore_file(src: &str, target: &str, file: &str) -> std::io::Result<()> {
    let mut input = fs::File::open(format!("{src}{file}"))?;
    let path = format!("{target}{file}");
    let destination = match fs::canonicalize(&path) {
        Ok(path) => path,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            match fs::symlink_metadata(&path) {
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
        Some(metadata) => metadata.permissions(),
        None => input.metadata()?.permissions(),
    };
    let parent = destination
        .parent()
        .ok_or_else(|| std::io::Error::other("rollback destination has no parent"))?;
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

/// A partial rollback snapshot must never become authoritative.
fn copy_snapshot(src: &str, target: &str, file: &str) -> std::io::Result<()> {
    let mut input = fs::File::open(format!("{src}{file}"))?;
    let mut output = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(format!("{target}{file}"))?;
    std::io::copy(&mut input, &mut output)?;
    output.sync_all()
}

/// Keep the same sorted, visible, nonempty files for ACLs, backup and apply.
/// Missing savedirs are normal until the first edit. A partial listing is not.
fn pending_configs(dir: &str) -> std::io::Result<Vec<String>> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut names = Vec::new();
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        if name.as_encoded_bytes().starts_with(b".") || fs::metadata(entry.path())?.len() == 0 {
            continue;
        }
        names.push(
            name.into_string()
                .map_err(|_| std::io::Error::other("invalid UCI package name"))?,
        );
    }
    names.sort_unstable();
    Ok(names)
}

/// rpc_uci_apply_access
fn apply_access(rctx: &Ctx, sid: &str, names: &[String]) -> i32 {
    if names.is_empty() {
        return status::NO_DATA;
    }
    for config in names {
        if !rctx
            .sessions
            .borrow_mut()
            .access(sid, "uci", config, "write")
        {
            return status::PERMISSION_DENIED;
        }
    }
    0
}

struct SnapshotDirs<'a> {
    files: &'a str,
    delta: &'a str,
    config: &'a str,
}

const SNAPSHOTS: SnapshotDirs<'static> = SnapshotDirs {
    files: SNAPSHOT_FILES,
    delta: SNAPSHOT_DELTA,
    config: UCI_DIR,
};

impl SnapshotDirs<'_> {
    fn backup(&self, savedir: &str, configs: &[String]) -> std::io::Result<()> {
        for config in configs {
            copy_snapshot(self.config, self.files, config)?;
            copy_snapshot(savedir, self.delta, config)?;
        }
        Ok(())
    }

    fn purge(&self) {
        purge_dir(self.files);
        purge_dir(self.delta);
    }
}

fn retire_rollback(rctx: &Ctx, paths: &SnapshotDirs<'_>) -> Vec<String> {
    paths.purge();
    let mut apply = rctx.apply.borrow_mut();
    apply.deadline = None;
    apply.rollback_in_progress = false;
    rctx.sessions.borrow_mut().apply_sid = None;
    std::mem::take(&mut apply.rollback_files)
}

/// Retry the entire original batch, including temporarily absent snapshots.
fn do_rollback(
    rctx: &Ctx,
    mut conn: Option<&mut Connection>,
    paths: &SnapshotDirs<'_>,
) -> std::io::Result<()> {
    let Some(sid) = rctx.sessions.borrow().apply_sid.clone() else {
        return Ok(());
    };
    let mut apply = rctx.apply.borrow_mut();
    // A queued notification for a previous commit must not publish the
    // partially restored batch. Success below reissues every affected event.
    if !apply.rollback_in_progress {
        apply.rollback_in_progress = true;
        let Apply {
            pending_events,
            rollback_files,
            ..
        } = &mut *apply;
        for config in rollback_files {
            pending_events.remove(config);
        }
        if pending_events.is_empty() {
            apply.event_retry = None;
        }
    }
    let names = &apply.rollback_files;
    let tmp = if apply_access(rctx, &sid, names) == 0 {
        rctx.sessions
            .borrow()
            .savedir(&sid)
            .map(|dir| format!("{dir}/"))
    } else {
        None
    };
    let mut failure = if let Some(tmp) = &tmp {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(tmp.trim_end_matches('/'))
            .err()
    } else {
        None
    };
    if names.is_empty() {
        failure = Some(std::io::Error::other("rollback snapshot is unavailable"));
    }
    for config in names {
        // The snapshot is already a committed config. Do not merge any deltas.
        let restored = restore_file(paths.files, paths.config, config).and_then(|()| {
            if let Some(tmp) = &tmp {
                restore_file(paths.delta, tmp, config)
            } else {
                Ok(())
            }
        });
        if let Err(error) = restored {
            failure = Some(error);
        }
    }
    if let Some(error) = failure {
        // A temporary flash/filesystem error must not consume the only backup.
        apply.deadline = Some(Instant::now() + Duration::from_secs(1));
        return Err(error);
    }
    drop(apply);
    let restored = retire_rollback(rctx, paths);
    // Restore every file before a procd event can wait for a reply. Manual
    // rollback retains its synchronous event attempts; a timer queues them.
    for config in &restored {
        published(rctx, conn.as_deref_mut(), config, true);
    }
    Ok(())
}

/// The apply rollback timer fired.
pub fn apply_timeout(rctx: &Ctx) {
    if let Err(error) = do_rollback(rctx, None, &SNAPSHOTS) {
        eprintln!("rpcd-rs: rollback failed, retaining snapshots for retry: {error}");
    }
}

/// Clamp the rollback timeout (seconds) to milliseconds for the apply deadline.
/// Matches rpc_uci_apply in uci.c:1663-1668:
///   `int msecs = (timeout > 0 && timeout <= INT_MAX / 1000) ? timeout * 1000 : INT_MAX;`
/// Non-positive or overflow values become i32::MAX ms to prevent the rollback
/// timer from firing immediately.
fn apply_rollback_msecs(timeout: i32) -> u64 {
    if timeout > 0 && timeout <= i32::MAX / 1000 {
        timeout as u64 * 1000
    } else {
        i32::MAX as u64
    }
}

fn apply(rctx: &Ctx, conn: &mut Connection, raw: &[u8]) -> Reply {
    let rollback = arg(raw, "rollback", MsgType::Int8)
        .and_then(|f| f.as_bool())
        .unwrap_or(false);
    let has_apply = rctx.sessions.borrow().apply_sid.is_some();
    if has_apply && rollback {
        return code(status::PERMISSION_DENIED);
    }
    let Some(sid) = arg_sid(raw) else {
        return code(status::INVALID_ARGUMENT);
    };
    if rctx
        .sessions
        .borrow()
        .apply_sid
        .as_deref()
        .is_some_and(|owner| owner != sid)
    {
        // Like confirm/rollback, unchecked apply may discard only this
        // session's snapshot. Other sessions must not cancel its safety timer.
        return code(status::PERMISSION_DENIED);
    }
    if rctx.apply.borrow().rollback_in_progress {
        return code(status::UNKNOWN_ERROR);
    }
    let dir = rctx.sessions.borrow().savedir(sid);
    if !has_apply && dir.is_none() {
        return code(status::NOT_FOUND);
    }
    let timeout: i32 = arg(raw, "timeout", MsgType::Int32)
        .and_then(|f| f.as_u32())
        .map(|v| v as i32)
        .unwrap_or(APPLY_TIMEOUT);
    if has_apply {
        // The owner explicitly made its pending apply permanent. There is no
        // snapshot left to restore or retry after this successful cancellation.
        retire_rollback(rctx, &SNAPSHOTS);
        return code(0);
    }
    SNAPSHOTS.purge();
    if let Some(dir) = dir {
        let mut ctx = Context::new();
        set_savedir(&mut ctx, &rctx.sessions.borrow(), Some(sid));
        // Preserve the existing empty-directory behavior for NO_DATA and
        // permission-denied requests, but never ignore a creation failure.
        let directories = [SNAPSHOT_FILES, SNAPSHOT_DELTA]
            .into_iter()
            .try_for_each(|path| {
                fs::DirBuilder::new()
                    .recursive(true)
                    .mode(0o700)
                    .create(path)
            });
        if directories.is_err() {
            return code(status::UNKNOWN_ERROR);
        }
        let Ok(configs) = pending_configs(&dir) else {
            return code(status::UNKNOWN_ERROR);
        };
        let ret = apply_access(rctx, sid, &configs);
        if ret != 0 {
            return code(ret);
        }
        // Back up the complete batch before committing its first package.
        if SNAPSHOTS.backup(&format!("{dir}/"), &configs).is_err() {
            SNAPSHOTS.purge();
            return code(status::UNKNOWN_ERROR);
        }
        if rollback {
            rctx.sessions.borrow_mut().apply_sid = Some(sid.to_owned());
            rctx.apply.borrow_mut().rollback_files = configs.clone();
        }
        for config in &configs {
            apply_config(rctx, &mut ctx, Some(conn), config);
            if ctx.err.is_some() {
                break;
            }
        }
        if rollback {
            rctx.apply.borrow_mut().deadline =
                Some(Instant::now() + Duration::from_millis(apply_rollback_msecs(timeout)));
        }
        return code(uci_status(&ctx));
    }
    code(0)
}

fn confirm(rctx: &Ctx, raw: &[u8]) -> Reply {
    let Some(sid) = arg_sid(raw) else {
        return code(status::INVALID_ARGUMENT);
    };
    let apply_sid = rctx.sessions.borrow().apply_sid.clone();
    let Some(apply_sid) = apply_sid else {
        return code(status::NO_DATA);
    };
    if apply_sid != sid {
        return code(status::PERMISSION_DENIED);
    }
    if rctx.apply.borrow().rollback_in_progress {
        return code(status::UNKNOWN_ERROR);
    }
    retire_rollback(rctx, &SNAPSHOTS);
    code(0)
}

fn rollback(rctx: &Ctx, conn: &mut Connection, raw: &[u8]) -> Reply {
    let apply_sid = rctx.sessions.borrow().apply_sid.clone();
    let Some(apply_sid) = apply_sid else {
        return code(status::NO_DATA);
    };
    let Some(sid) = arg_sid(raw) else {
        return code(status::INVALID_ARGUMENT);
    };
    if apply_sid != sid {
        return code(status::PERMISSION_DENIED);
    }
    match do_rollback(rctx, Some(conn), &SNAPSHOTS) {
        Ok(()) => code(0),
        Err(error) => {
            eprintln!("rpcd-rs: rollback failed, retaining snapshots for retry: {error}");
            code(status::UNKNOWN_ERROR)
        }
    }
}

/// rpc_uci_reload: `/sbin/reload_config` two seconds after the reply.
fn reload_config(ctx: &Ctx) -> Reply {
    ctx.delayed.borrow_mut().exec(&["/sbin/reload_config"])
}

pub fn call(rctx: &Ctx, conn: &mut Connection, method: &str, raw: &[u8]) -> Reply {
    match method {
        "configs" => configs(),
        "get" => get_common(rctx, raw, false),
        "state" => get_common(rctx, raw, true),
        "add" => add(rctx, raw),
        "set" => set(rctx, raw),
        "delete" => delete(rctx, raw),
        "rename" => rename(rctx, raw),
        "order" => order(rctx, raw),
        "changes" => changes(rctx, raw),
        "revert" => revert_commit(rctx, conn, raw, false),
        "commit" => revert_commit(rctx, conn, raw, true),
        "apply" => apply(rctx, conn, raw),
        "confirm" => confirm(rctx, raw),
        "rollback" => rollback(rctx, conn, raw),
        "reload_config" => reload_config(rctx),
        _ => code(status::METHOD_NOT_FOUND),
    }
}

#[cfg(test)]
mod reply_capacity_tests {
    use super::*;

    struct Fixture(std::path::PathBuf);
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn fixture() -> (Fixture, Ctx) {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "rpcd-uci-session-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
        let fixture = Fixture(root);
        let rctx = Ctx {
            socket: None,
            exec_timeout_ms: 1000,
            sessions: std::cell::RefCell::new(crate::session::Store::at(
                fixture.0.to_str().unwrap(),
            )),
            apply: Default::default(),
            delayed: Default::default(),
            uci_read_cache: Default::default(),
        };
        (fixture, rctx)
    }

    #[test]
    fn markers_coalesce_and_a_later_publication_survives_a_claim() {
        let (root, _) = fixture();
        let run = root.0.to_str().unwrap();
        let mark = |name| mark_for_scan(run, name).unwrap();
        mark("demo-net");
        mark("demo-net");
        mark("../bad");
        assert!(!root.0.join("bad").exists());
        let dir = root.0.join("reload-pending");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::rename(dir.join("demo-net"), root.0.join("claimed")).unwrap();
        mark("demo-net");
        assert!(dir.join("demo-net").is_file() && root.0.join("claimed").is_file());
    }

    #[test]
    fn discovery_never_applies_a_partial_directory() {
        let (root, _) = fixture();
        let dir = root.0.to_str().unwrap();
        assert!(pending_configs(&format!("{dir}/missing"))
            .unwrap()
            .is_empty());
        for (name, data) in [(".ignored", "x"), ("empty", ""), ("z", "z"), ("a", "a")] {
            fs::write(root.0.join(name), data).unwrap();
        }
        let link = root.0.join("pending");
        std::os::unix::fs::symlink("missing", &link).unwrap();
        assert!(pending_configs(dir).is_err());
        fs::remove_file(link).unwrap();
        assert_eq!(pending_configs(dir).unwrap(), ["a", "z"]);
    }

    #[test]
    fn rollback_retries_exact_members_until_all_backups_return() {
        for (missing, owner_expires) in [
            ("files/a", false),
            ("files/z", false),
            ("delta/a", false),
            ("delta/z", false),
            ("files/z", true),
        ] {
            let (root, rctx) = fixture();
            let sid = rctx.sessions.borrow_mut().create(120).unwrap();
            let saved = rctx.sessions.borrow().savedir(&sid).unwrap();
            let subdir = |name| format!("{}/{name}/", root.0.display());
            let paths = SnapshotDirs {
                files: &subdir("files"),
                delta: &subdir("delta"),
                config: &subdir("config"),
            };
            for dir in [paths.files, paths.delta, paths.config, &saved] {
                fs::create_dir(dir).unwrap();
            }
            // Even an initially empty config must recover its nonempty delta.
            for name in ["a", "z"] {
                rctx.sessions.borrow_mut().get(&sid).unwrap().grant(
                    "uci",
                    Some(name),
                    Some("write"),
                );
                fs::write(format!("{}{name}", paths.config), "").unwrap();
                fs::write(format!("{saved}/{name}"), name).unwrap();
            }
            let configs = pending_configs(&saved).unwrap();
            assert_eq!(apply_access(&rctx, &sid, &configs), 0);
            paths.backup(&format!("{saved}/"), &configs).unwrap();
            for name in &configs {
                fs::write(format!("{}{name}", paths.config), "new").unwrap();
                fs::write(format!("{saved}/{name}"), "").unwrap();
            }
            rctx.sessions.borrow_mut().apply_sid = Some(sid.clone());
            rctx.apply.borrow_mut().rollback_files = configs;
            trigger_event(&rctx, None, "a");
            trigger_event(&rctx, None, "other");
            // Include an older, unrelated snapshot and interrupt one pair.
            fs::write(root.0.join("files/old"), "unrelated").unwrap();
            let hidden = root.0.join("hidden");
            fs::rename(root.0.join(missing), &hidden).unwrap();
            for _ in 0..2 {
                assert!(do_rollback(&rctx, None, &paths).is_err(), "{missing}");
                let apply = rctx.apply.borrow();
                assert!(apply.rollback_in_progress && apply.deadline.is_some());
                assert_eq!(apply.rollback_files, ["a", "z"]);
                assert_eq!(rctx.sessions.borrow().apply_sid.as_ref(), Some(&sid));
                assert_eq!(apply.pending_events, ["other".to_string()].into());
            }
            if owner_expires {
                rctx.sessions.borrow_mut().destroy(&sid);
            }
            fs::rename(&hidden, root.0.join(missing)).unwrap();
            do_rollback(&rctx, None, &paths).unwrap();
            // A late duplicate must neither re-arm a retry nor touch files.
            do_rollback(&rctx, None, &paths).unwrap();
            for name in ["a", "z"] {
                assert_eq!(fs::read(root.0.join("config").join(name)).unwrap(), b"");
                if owner_expires {
                    assert!(!std::path::Path::new(&saved).exists());
                } else {
                    assert_eq!(
                        fs::read(format!("{saved}/{name}")).unwrap(),
                        name.as_bytes()
                    );
                }
            }
            assert!(!root.0.join("config/old").exists());
            assert!(!root.0.join("files").exists() && !root.0.join("delta").exists());
            assert!(rctx.sessions.borrow().apply_sid.is_none());
            let apply = rctx.apply.borrow();
            assert!(!apply.rollback_in_progress && apply.deadline.is_none());
            assert!(apply.rollback_files.is_empty());
            assert_eq!(
                apply.pending_events,
                ["a", "other", "z"].map(str::to_owned).into()
            );
        }
    }

    #[test]
    fn session_delta_paths_keep_get_set_isolated_and_unknown_sessions_fail_closed() {
        let (fixture, rctx) = fixture();
        let config = fixture.0.join("config");
        fs::create_dir(&config).unwrap();
        fs::write(
            config.join("network"),
            b"config interface 'lan'\noption proto 'dhcp'\n",
        )
        .unwrap();
        let sid = rctx.sessions.borrow_mut().create(120).unwrap();
        let other = rctx.sessions.borrow_mut().create(120).unwrap();
        for id in [&sid, &other] {
            let mut sessions = rctx.sessions.borrow_mut();
            let session = sessions.get(id).unwrap();
            session.grant("uci", Some("network"), Some("read"));
            session.grant("uci", Some("network"), Some("write"));
        }
        let context = || {
            let mut ctx = Context::new();
            ctx.set_confdir(config.to_str().unwrap());
            ctx.set_conf2dir("");
            ctx
        };
        let mut writer = context();
        assert!(write_access(&rctx, &mut writer, Some(&sid), "network"));
        assert!(!writer.savedir.contains(&sid));
        let mut ptr = Ptr {
            package: Some("network".into()),
            section: Some("lan".into()),
            ..Ptr::default()
        };
        let mut fields = BlobBuf::new();
        fields.msg_string("proto", "static");
        let value = blob::fields(fields.payload()).next().unwrap();
        assert_eq!(merge_set(&mut writer, &value, &mut ptr), 0);
        delta::save(&mut writer, ptr.p.unwrap()).unwrap();
        assert!(std::path::Path::new(&writer.savedir)
            .join("network")
            .is_file());
        assert!(!fixture.0.join(format!("uci-{sid}")).exists());

        for (id, expected) in [(&sid, "static"), (&other, "dhcp")] {
            let mut reader = context();
            assert!(read_access(&rctx, &mut reader, Some(id), "network"));
            let index = file::load(&mut reader, "network").unwrap();
            assert_eq!(
                reader.root[index].sections[0].options[0].value,
                OptionValue::Str(expected.into())
            );
        }
        let mut denied = context();
        assert!(!write_access(
            &rctx,
            &mut denied,
            Some("unknown"),
            "network"
        ));
        assert_eq!(denied.savedir, "/dev/null");
        assert_eq!(denied.delta_path, ["/dev/null"]);
        assert!(!read_access(&rctx, &mut denied, Some("unknown"), "network"));
        set_savedir(&mut denied, &rctx.sessions.borrow(), None);
        assert_eq!(denied.savedir, "/tmp/.uci");
        rctx.sessions.borrow_mut().destroy(&sid);
        assert!(!std::path::Path::new(&writer.savedir).exists());
        assert!(rctx.sessions.borrow().savedir(&sid).is_none());
    }

    #[test]
    fn whole_package_capacity_covers_padding_lists_and_raw_values() {
        for sections in [0, 1, 64] {
            let mut p = owrt_uci::Package::new("sample");
            for i in 0..sections {
                p.sections.push(owrt_uci::Section {
                    name: format!("section{i}"),
                    ty: "example".into(),
                    anonymous: i % 2 != 0,
                    options: vec![
                        owrt_uci::Opt {
                            name: "raw".into(),
                            value: OptionValue::Str(b"raw\xff".as_slice().into()),
                        },
                        owrt_uci::Opt {
                            name: "list".into(),
                            value: OptionValue::List(vec!["".into(), "123456789".into()]),
                        },
                    ],
                });
            }
            let capacity = package_reply_capacity(&p);
            let mut b = BlobBuf::with_capacity(capacity);
            dump_package(&mut b, &p, "values", None, None);
            assert_eq!(b.into_payload().len() + 4, capacity);
        }
        let mut p = owrt_uci::Package::new("sample");
        p.sections.push(owrt_uci::Section {
            name: "s".into(),
            ty: "t".into(),
            anonymous: false,
            options: vec![owrt_uci::Opt {
                name: "large".into(),
                value: OptionValue::Str(vec![b'x'; 100_000].into()),
            }],
        });
        assert_eq!(package_reply_capacity(&p), 64 * 1024);
        let mut b = BlobBuf::with_capacity(package_reply_capacity(&p));
        dump_package(&mut b, &p, "values", None, None);
        assert!(b.into_payload().len() > 100_000);
    }

    /// Lock the rollback timeout clamping that matches uci.c rpc_uci_apply:
    ///   `int msecs = (timeout > 0 && timeout <= INT_MAX / 1000) ? timeout * 1000 : INT_MAX;`
    #[test]
    fn apply_rollback_msecs_clamping() {
        let max = i32::MAX as u64;
        // Non-positive values clamp to i32::MAX ms.
        assert_eq!(apply_rollback_msecs(0), max);
        assert_eq!(apply_rollback_msecs(-1), max);
        assert_eq!(apply_rollback_msecs(i32::MIN), max);
        // Normal positive values: seconds * 1000.
        assert_eq!(apply_rollback_msecs(1), 1000);
        assert_eq!(apply_rollback_msecs(60), 60_000);
        // Boundary: largest value that does not overflow i32 when * 1000.
        let boundary = i32::MAX / 1000;
        assert_eq!(apply_rollback_msecs(boundary), boundary as u64 * 1000);
        // One past the boundary overflows, clamped to i32::MAX.
        assert_eq!(apply_rollback_msecs(boundary + 1), max);
        // i32::MAX itself overflows, clamped.
        assert_eq!(apply_rollback_msecs(i32::MAX), max);
    }
}
