//! `/ubus` JSON-RPC 2.0 bridge with uhttpd's exact response shapes and error
//! codes, plus blobmsg <-> JSON conversion.

use crate::http::{Method, Request, Response, Sink};
use owrt_ubus::convert::{append_fields_json, json_to_fields};
use owrt_ubus::json::{self, Json};
use owrt_ubus::{blob, BlobBuf, Connection};
use std::io::{self, Write};
use std::ops::{Deref, DerefMut};
use std::sync::Mutex;

pub const DEFAULT_SID: &str = "00000000000000000000000000000000";
pub const MAX_POST: usize = 65536;
// uhttpd 93b05e0 (OpenWrt 25.12.7): wire schema, independent of
// the number of entries/bytes allowed in the returned ubus signatures.
const MAX_LIST_PATHS: usize = 512;

#[derive(Clone, Copy)]
enum RpcError {
    Parse,
    Method,
    Params,
    Internal,
    Object,
    Access,
    Timeout,
}

impl RpcError {
    fn code_message(self) -> (i64, &'static str) {
        match self {
            RpcError::Parse => (-32700, "Parse error"),
            RpcError::Method => (-32601, "Method not found"),
            RpcError::Params => (-32602, "Invalid parameters"),
            RpcError::Internal => (-32603, "Internal error"),
            RpcError::Object => (-32000, "Object not found"),
            RpcError::Access => (-32002, "Access denied"),
            RpcError::Timeout => (-32003, "ubus request timed out"),
        }
    }
}

pub struct Bridge {
    pub socket: Option<String>,
    pub noauth: bool,
    pub cors: bool,
    pub timeout_ms: i32,
    pub events_retry: i32,
    pub record_calls: bool,
    pub idle: Mutex<Vec<Connection>>,
    /// object -> method -> count, exported for the stage-5 call inventory
    pub calls: Mutex<CallStats>,
}

// Optional --call-log only. Retain the first keys, continue counting
// known calls and expose omissions separately from actual method names.
#[derive(Default)]
pub struct CallStats<const KEYS: usize = 1024, const BYTES: usize = { 4 * MAX_POST }> {
    rows: Vec<(String, String, u64)>,
    bytes: usize,
    omitted: u64,
}

impl<const KEYS: usize, const BYTES: usize> CallStats<KEYS, BYTES> {
    fn record(&mut self, object: &str, method: &str) {
        if let Some(entry) = self
            .rows
            .iter_mut()
            .find(|(o, m, _)| o == object && m == method)
        {
            entry.2 = entry.2.saturating_add(1);
            return;
        }
        let cost = object.len().saturating_add(method.len());
        if self.rows.len() >= KEYS || cost > BYTES - self.bytes {
            self.omitted = self.omitted.saturating_add(1);
            return;
        }
        self.rows.push((object.to_owned(), method.to_owned(), 1));
        self.bytes += cost;
    }

    fn inventory(&self) -> String {
        use std::fmt::Write as _;
        let mut out = String::new();
        let mut sorted: Vec<_> = self.rows.iter().collect();
        sorted.sort_unstable();
        for (object, method, count) in sorted {
            let _ = writeln!(out, "{object} {method} {count}");
        }
        if self.omitted != 0 {
            let _ = writeln!(out, "# omitted_calls {}", self.omitted);
        }
        out
    }
}

impl Bridge {
    fn connect(&self) -> io::Result<Lease<'_>> {
        let mut idle = self
            .idle
            .lock()
            .expect("shared daemon state poisoned by a panic");
        while let Some(conn) = idle.pop() {
            if connected(&conn) {
                return Ok(Lease {
                    conn: Some(conn),
                    bridge: self,
                });
            }
        }
        drop(idle);
        Ok(Lease {
            conn: Some(Connection::connect(self.socket.as_deref())?),
            bridge: self,
        })
    }

    fn record(&self, object: &str, method: &str) {
        if !self.record_calls {
            return;
        }
        if let Ok(mut calls) = self.calls.lock() {
            calls.record(object, method);
        }
    }

    pub fn call_inventory(&self) -> String {
        self.calls
            .lock()
            .map(|calls| calls.inventory())
            .unwrap_or_default()
    }
}

fn connected(conn: &Connection) -> bool {
    use owrt_ubus::sys::{poll_fds, PollFd, POLLERR, POLLHUP};
    let mut fds = [PollFd {
        fd: conn.as_raw_fd(),
        events: 0,
        revents: 0,
    }];
    poll_fds(&mut fds, 0).is_ok() && fds[0].revents & (POLLHUP | POLLERR) == 0
}

/// Reuse connections between calls without serialising long RPCs behind one
/// mutex. A checked-out connection belongs to one HTTP worker until its reply.
struct Lease<'a> {
    conn: Option<Connection>,
    bridge: &'a Bridge,
}

impl Deref for Lease<'_> {
    type Target = Connection;
    fn deref(&self) -> &Connection {
        self.conn.as_ref().expect("live lease")
    }
}
impl DerefMut for Lease<'_> {
    fn deref_mut(&mut self) -> &mut Connection {
        self.conn.as_mut().expect("live lease")
    }
}
impl Drop for Lease<'_> {
    fn drop(&mut self) {
        // A reply that arrived after its call timed out sits in `pending`
        // and nothing on the bridge ever reads it; keeping such a connection
        // would retain one stale reply per timeout (R88 httpd H-06).
        if let Some(conn) = self
            .conn
            .take()
            .filter(|c| !c.has_pending() && connected(c))
        {
            let mut idle = self
                .bridge
                .idle
                .lock()
                .expect("shared daemon state poisoned by a panic");
            if idle.len() < 8 {
                idle.push(conn);
            }
        }
    }
}

fn signature_to_json(signature: &[u8]) -> Json {
    Json::Object(
        blob::fields(signature)
            .map(|method| {
                let args = method
                    .children()
                    .map(|arg| {
                        let kind = match arg.as_u32().unwrap_or(0) {
                            7 => "boolean",
                            5 => "number",
                            3 => "string",
                            1 => "array",
                            2 => "object",
                            _ => "unknown",
                        };
                        (arg.name.to_owned(), Json::Str(kind.to_owned()))
                    })
                    .collect();
                (method.name.to_owned(), Json::Object(args))
            })
            .collect(),
    )
}

fn rpc_id_ref(obj: Option<&Json>) -> &Json {
    static NULL: Json = Json::Null;
    obj.and_then(|o| o.get("id")).unwrap_or(&NULL)
}

/// Variable JSON values for `list` and test helpers; `call` encodes straight
/// into the caller's reusable output buffer.
enum RpcResponse {
    Json {
        id: Json,
        error: bool,
        value: Json,
    },
    #[cfg(test)]
    Encoded(Vec<u8>),
}

fn append_rpc_header(out: &mut Vec<u8>, id: &Json, error: bool) {
    out.extend_from_slice(b"{\"jsonrpc\":\"2.0\",\"id\":");
    id.append_to(out);
    out.extend_from_slice(if error {
        b",\"error\":"
    } else {
        b",\"result\":"
    });
}

fn append_rpc_error(out: &mut Vec<u8>, id: &Json, error: RpcError) {
    let (code, message) = error.code_message();
    append_rpc_header(out, id, true);
    out.extend_from_slice(b"{\"code\":");
    Json::Int(code).append_to(out);
    out.extend_from_slice(b",\"message\":\"");
    out.extend_from_slice(message.as_bytes());
    out.extend_from_slice(b"\"}}");
}

fn append_ubus_error(out: &mut Vec<u8>, id: &Json, status: i32) {
    append_rpc_header(out, id, true);
    out.extend_from_slice(b"{\"code\":");
    Json::Int(status as i64).append_to(out);
    out.extend_from_slice(b",\"message\":");
    Json::Str(owrt_ubus::status::name(status)).append_to(out);
    out.extend_from_slice(b"}}");
}

impl RpcResponse {
    fn append_to(&self, out: &mut Vec<u8>) {
        match self {
            Self::Json { id, error, value } => {
                append_rpc_header(out, id, *error);
                value.append_to(out);
                out.push(b'}');
            }
            #[cfg(test)]
            Self::Encoded(bytes) => out.extend_from_slice(bytes),
        }
    }

    #[cfg(test)]
    fn into_bytes(self) -> Vec<u8> {
        if let Self::Encoded(bytes) = self {
            return bytes;
        }
        let mut out = Vec::with_capacity(128);
        self.append_to(&mut out);
        out
    }
}

#[cfg(test)]
fn rpc_batch(
    responses: impl Iterator<Item = RpcResponse>,
    mut emit: impl FnMut(&[u8]) -> io::Result<()>,
) -> io::Result<()> {
    let mut out = Vec::with_capacity(128);
    emit(b"[")?;
    for (index, response) in responses.enumerate() {
        out.clear();
        if index != 0 {
            out.push(b',');
        }
        response.append_to(&mut out);
        // One reply at a time: a blocked HTTP writer stops evaluating later
        // RPCs instead of materialising a batch-sized response in memory.
        emit(&out)?;
    }
    emit(b"]")
}

fn rpc_error(id: Json, error: RpcError) -> RpcResponse {
    let (code, message) = error.code_message();
    RpcResponse::Json {
        id,
        error: true,
        value: Json::Object(vec![
            ("code".into(), Json::Int(code)),
            ("message".into(), Json::Str(message.into())),
        ]),
    }
}

fn rpc_result(id: Json, result: Json) -> RpcResponse {
    RpcResponse::Json {
        id,
        error: false,
        value: result,
    }
}

fn fill_access_query(
    b: &mut BlobBuf,
    sid: &[u8],
    scope: Option<&str>,
    object: &[u8],
    function: &str,
) {
    b.reset_bounded(4096);
    b.msg_string_bytes("ubus_rpc_session", sid);
    if let Some(scope) = scope {
        b.msg_string("scope", scope);
    }
    b.msg_string_bytes("object", object)
        .msg_string("function", function);
}

/// Shared wire contract, not a local ACL evaluator. The JSON bridge omits
/// scope (ubus); native CGI always supplies cgi-io or file explicitly.
pub(crate) fn access_query(
    sid: &[u8],
    scope: Option<&str>,
    object: &[u8],
    function: &str,
) -> BlobBuf {
    let mut b = BlobBuf::with_capacity(96 + sid.len() + object.len() + function.len());
    fill_access_query(&mut b, sid, scope, object, function);
    b
}

fn invoke_access_check(
    conn: &mut Connection,
    session_id: u32,
    buf: &mut BlobBuf,
    sid: &str,
    object: &str,
    function: &str,
    timeout_ms: i32,
) -> io::Result<(i32, bool)> {
    fill_access_query(buf, sid.as_bytes(), None, object.as_bytes(), function);
    let mut granted = false;
    let status =
        conn.invoke_with_data(session_id, "access", buf.payload(), timeout_ms, |attrs| {
            if granted {
                return;
            }
            for a in blob::iter(attrs) {
                if a.id == owrt_ubus::attr::DATA
                    && blob::fields(a.payload)
                        .any(|f| f.name == "access" && f.as_bool() == Some(true))
                {
                    granted = true;
                    return;
                }
            }
        })?;
    Ok((status, granted))
}

fn allowed(
    conn: &mut Connection,
    bridge: &Bridge,
    sid: &str,
    object: &str,
    function: &str,
) -> bool {
    let Ok(session_id) = conn.lookup_id("session", bridge.timeout_ms) else {
        return false;
    };
    let mut buf = BlobBuf::with_capacity(96 + sid.len() + object.len() + function.len());
    matches!(
        invoke_access_check(
            conn,
            session_id,
            &mut buf,
            sid,
            object,
            function,
            bridge.timeout_ms / 2,
        ),
        Ok((owrt_ubus::status::OK, true))
    )
}

/// Per-HTTP-request execution state for `/ubus` single and batch calls.
/// Reuses one ubus connection lease, caches resolved object/session IDs across
/// items in the same batch (re-verifying on `NOT_FOUND` so restarts and
/// removals preserve exact error semantics), and reuses request/reply buffers.
struct BatchState<'a, 'b> {
    bridge: &'a Bridge,
    lease: Option<Lease<'a>>,
    session_id: Option<u32>,
    obj_ids: Vec<(&'b str, u32)>,
    req_buf: BlobBuf,
    reply_fields: Vec<u8>,
}

const MAX_BATCH_OBJ_CACHE: usize = 32;
const MAX_RETAINED_REPLY: usize = 64 * 1024;

struct CallSpec<'b> {
    id: &'b Json,
    sid: &'b str,
    object: &'b str,
    function: &'b str,
    args: &'b Json,
    legacy: bool,
}

impl<'a, 'b> BatchState<'a, 'b> {
    fn new(bridge: &'a Bridge) -> Self {
        Self {
            bridge,
            lease: None,
            session_id: None,
            obj_ids: Vec::new(),
            req_buf: BlobBuf::with_capacity(256),
            reply_fields: Vec::new(),
        }
    }

    fn reset_conn(&mut self) {
        self.lease = None;
        self.session_id = None;
        self.obj_ids.clear();
    }

    fn ensure_conn(&mut self) -> io::Result<&mut Connection> {
        if self.lease.as_ref().is_some_and(|c| c.has_pending()) {
            self.reset_conn();
        }
        if self.lease.is_none() {
            self.lease = Some(self.bridge.connect()?);
        }
        Ok(self.lease.as_mut().expect("connected lease"))
    }

    fn lookup_object(&mut self, object: &'b str) -> Option<(u32, bool)> {
        if let Some(&(_, id)) = self.obj_ids.iter().find(|&&(name, _)| name == object) {
            return Some((id, true));
        }
        let timeout_ms = self.bridge.timeout_ms;
        let id = match self.ensure_conn().ok()?.lookup_id(object, timeout_ms) {
            Ok(id) => id,
            Err(e) => {
                if owrt_ubus::conn::error_status(&e).is_none() {
                    self.reset_conn();
                }
                return None;
            }
        };
        if self.obj_ids.len() < MAX_BATCH_OBJ_CACHE {
            self.obj_ids.push((object, id));
        }
        Some((id, false))
    }

    fn set_cached_object(&mut self, object: &'b str, id: u32) {
        if let Some(slot) = self.obj_ids.iter_mut().find(|(name, _)| *name == object) {
            slot.1 = id;
        } else if self.obj_ids.len() < MAX_BATCH_OBJ_CACHE {
            self.obj_ids.push((object, id));
        }
    }

    fn remove_cached_object(&mut self, object: &str) {
        if let Some(pos) = self.obj_ids.iter().position(|(name, _)| *name == object) {
            self.obj_ids.swap_remove(pos);
        }
    }

    fn allowed(&mut self, sid: &str, object: &str, function: &str) -> bool {
        let timeout_ms = self.bridge.timeout_ms;
        let (session_id, from_cache) = match self.session_id {
            Some(id) => (id, true),
            None => {
                let Ok(conn) = self.ensure_conn() else {
                    return false;
                };
                match conn.lookup_id("session", timeout_ms) {
                    Ok(id) => {
                        self.session_id = Some(id);
                        (id, false)
                    }
                    Err(e) => {
                        if owrt_ubus::conn::error_status(&e).is_none() {
                            self.reset_conn();
                        }
                        return false;
                    }
                }
            }
        };
        let req_buf = &mut self.req_buf;
        let conn = self.lease.as_mut().expect("lease held after lookup");
        match invoke_access_check(
            conn,
            session_id,
            req_buf,
            sid,
            object,
            function,
            timeout_ms / 2,
        ) {
            Ok((owrt_ubus::status::OK, granted)) => granted,
            Ok((owrt_ubus::status::NOT_FOUND, _)) if from_cache => {
                // `session` may have restarted with a new object ID; refresh once.
                match conn.lookup_id("session", timeout_ms) {
                    Ok(new_id) => {
                        self.session_id = Some(new_id);
                        if new_id == session_id {
                            return false;
                        }
                        matches!(
                            invoke_access_check(
                                conn,
                                new_id,
                                req_buf,
                                sid,
                                object,
                                function,
                                timeout_ms / 2,
                            ),
                            Ok((owrt_ubus::status::OK, true))
                        )
                    }
                    Err(e) => {
                        self.session_id = None;
                        if owrt_ubus::conn::error_status(&e).is_none() {
                            self.reset_conn();
                        }
                        false
                    }
                }
            }
            Ok(_) => false,
            Err(e) => {
                if owrt_ubus::conn::error_status(&e).is_none() {
                    self.reset_conn();
                }
                false
            }
        }
    }

    fn do_call_into(&mut self, call: CallSpec<'b>, out: &mut Vec<u8>) {
        let CallSpec {
            id,
            sid,
            object,
            function,
            args,
            legacy,
        } = call;
        let Some((objid, from_cache)) = self.lookup_object(object) else {
            // The C lookup_id fails when its bus is disconnected too.
            append_rpc_error(out, id, RpcError::Object);
            return;
        };
        if !self.bridge.noauth && !self.allowed(sid, object, function) {
            append_rpc_error(out, id, RpcError::Access);
            return;
        }
        let Json::Object(items) = args else {
            append_rpc_error(out, id, RpcError::Params);
            return;
        };
        if items.iter().any(|(k, _)| k == "ubus_rpc_session") {
            append_rpc_error(out, id, RpcError::Params);
            return;
        }
        self.bridge.record(object, function);
        self.req_buf.reset_bounded(4096);
        for (name, value) in items {
            json_to_fields(&mut self.req_buf, name, value);
        }
        self.req_buf.msg_string("ubus_rpc_session", sid);
        let timeout_ms = self.bridge.timeout_ms;
        if self.ensure_conn().is_err() {
            append_rpc_error(out, id, RpcError::Object);
            return;
        }
        let payload = self.req_buf.payload();
        let res = {
            let conn = self.lease.as_mut().expect("connected lease");
            conn.invoke_status_into(objid, function, payload, timeout_ms, &mut self.reply_fields)
        };
        let res = match res {
            Ok(owrt_ubus::status::NOT_FOUND) if from_cache => {
                // Distinguish a disappeared/restarted cached object from a
                // method legitimately returning UBUS_STATUS_NOT_FOUND.
                let fresh = self
                    .lease
                    .as_mut()
                    .expect("connected lease")
                    .lookup_id(object, timeout_ms);
                match fresh {
                    Ok(new_id) if new_id == objid => Ok(owrt_ubus::status::NOT_FOUND),
                    Ok(new_id) => {
                        self.set_cached_object(object, new_id);
                        self.lease
                            .as_mut()
                            .expect("connected lease")
                            .invoke_status_into(
                                new_id,
                                function,
                                self.req_buf.payload(),
                                timeout_ms,
                                &mut self.reply_fields,
                            )
                    }
                    Err(e) => {
                        self.remove_cached_object(object);
                        if owrt_ubus::conn::error_status(&e).is_none() {
                            self.reset_conn();
                        }
                        append_rpc_error(out, id, RpcError::Object);
                        return;
                    }
                }
            }
            other => other,
        };
        match res {
            Err(e)
                if e.kind() == io::ErrorKind::TimedOut
                    || owrt_ubus::conn::error_status(&e) == Some(owrt_ubus::status::TIMEOUT) =>
            {
                if self.lease.as_ref().is_some_and(|c| c.has_pending()) {
                    self.reset_conn();
                }
                append_rpc_error(out, id, RpcError::Timeout);
            }
            Err(_) => {
                self.reset_conn();
                append_rpc_error(out, id, RpcError::Internal);
            }
            Ok(status) => {
                append_call_result(out, id, legacy, status, &self.reply_fields);
            }
        }
        if self.reply_fields.capacity() > MAX_RETAINED_REPLY {
            self.reply_fields = Vec::new();
        }
    }

    fn do_list_into(&mut self, id: &Json, params: Option<&Json>, out: &mut Vec<u8>) {
        let timeout_ms = self.bridge.timeout_ms;
        let Ok(conn) = self.ensure_conn() else {
            append_rpc_error(out, id, RpcError::Internal);
            return;
        };
        list_response(
            id.clone(),
            params,
            |path| conn.lookup(path, timeout_ms),
            owrt_ubus::conn::MAX_DATA_FRAMES,
            owrt_ubus::conn::MAX_DATA_BYTES,
        )
        .append_to(out);
    }

    fn handle_object_into(&mut self, obj: &'b Json, legacy: bool, out: &mut Vec<u8>) {
        let id = rpc_id_ref(Some(obj));
        let Json::Object(_) = obj else {
            append_rpc_error(out, id, RpcError::Parse);
            return;
        };
        if obj.get("jsonrpc").and_then(Json::as_str) != Some("2.0") {
            append_rpc_error(out, id, RpcError::Parse);
            return;
        }
        let Some(method) = obj.get("method").and_then(Json::as_str) else {
            append_rpc_error(out, id, RpcError::Parse);
            return;
        };
        match method {
            "call" => {
                let params = obj.get("params").and_then(Json::as_array).unwrap_or(&[]);
                let sid = params.first().and_then(Json::as_str);
                let sid = match sid {
                    Some(s) if !s.is_empty() => s,
                    _ if self.bridge.noauth => DEFAULT_SID,
                    Some(s) => s,
                    None => {
                        append_rpc_error(out, id, RpcError::Parse);
                        return;
                    }
                };
                let object = params.get(1).and_then(Json::as_str);
                let function = params.get(2).and_then(Json::as_str);
                let args = params.get(3);
                let (Some(object), Some(function), Some(args @ Json::Object(_))) =
                    (object, function, args)
                else {
                    append_rpc_error(out, id, RpcError::Parse);
                    return;
                };
                self.do_call_into(
                    CallSpec {
                        id,
                        sid,
                        object,
                        function,
                        args,
                        legacy,
                    },
                    out,
                );
            }
            "list" => self.do_list_into(id, obj.get("params"), out),
            _ => append_rpc_error(out, id, RpcError::Method),
        }
    }
}

fn append_call_result(out: &mut Vec<u8>, id: &Json, legacy: bool, status: i32, data: &[u8]) {
    if !legacy && status != 0 {
        append_ubus_error(out, id, status);
        return;
    }
    let has_data = !data.is_empty();
    let start = out.len();
    append_rpc_header(out, id, false);
    if legacy {
        out.push(b'[');
        Json::Int(status as i64).append_to(out);
        if has_data {
            out.push(b',');
        }
    }
    if has_data {
        if append_fields_json(data, out).is_err() {
            out.truncate(start);
            append_rpc_error(out, id, RpcError::Internal);
            return;
        }
    } else if !legacy {
        out.extend_from_slice(b"null");
    }
    if legacy {
        out.push(b']');
    }
    out.push(b'}');
}

/// Execute one `call`, returning the JSON-RPC response object.
#[cfg(test)]
fn do_call(
    bridge: &Bridge,
    id: Json,
    sid: &str,
    object: &str,
    function: &str,
    args: &Json,
    legacy: bool,
) -> RpcResponse {
    let mut out = Vec::with_capacity(128);
    let mut state = BatchState::new(bridge);
    state.do_call_into(
        CallSpec {
            id: &id,
            sid,
            object,
            function,
            args,
            legacy,
        },
        &mut out,
    );
    RpcResponse::Encoded(out)
}

#[cfg(test)]
fn rpc_call_result(id: Json, legacy: bool, reply: &owrt_ubus::Reply) -> RpcResponse {
    let data = reply.fields_view();
    // Bound the initial reservation: a large malformed or non-string field
    // can render as a very short value. Escaped output may still grow normally.
    let mut out = Vec::with_capacity(data.len().clamp(128, 32 * 1024));
    append_call_result(&mut out, &id, legacy, reply.status, &data);
    RpcResponse::Encoded(out)
}

// A list of paths can combine many independent lookups. Do not retain
// several full response budgets or turn a local admission error into a
// successful partial/empty result. Preserve the usual missing-object rule.
fn list_response(
    id: Json,
    params: Option<&Json>,
    mut lookup: impl FnMut(Option<&str>) -> io::Result<Vec<owrt_ubus::LookupEntry>>,
    max_entries: usize,
    mut bytes: usize,
) -> RpcResponse {
    match params {
        Some(Json::Array(paths)) => {
            if paths.len() > MAX_LIST_PATHS || paths.iter().any(|v| v.as_str().is_none()) {
                return rpc_error(id, RpcError::Params);
            }
            let mut table = Vec::new();
            let mut seen = std::collections::BTreeSet::new();
            for path in paths.iter().filter_map(Json::as_str) {
                if !seen.insert(path) {
                    continue;
                }
                let entries = match lookup(Some(path)) {
                    Ok(entries) => entries,
                    Err(error) if error.kind() == io::ErrorKind::OutOfMemory => {
                        return rpc_error(id, RpcError::Internal);
                    }
                    Err(_) => continue,
                };
                for entry in entries {
                    let cost = entry.path.len().saturating_add(entry.signature.len());
                    if table.len() >= max_entries || cost > bytes {
                        return rpc_error(id, RpcError::Internal);
                    }
                    bytes -= cost;
                    table.push((entry.path, signature_to_json(&entry.signature)));
                }
            }
            rpc_result(id, Json::Object(table))
        }
        _ => {
            let names = match lookup(None) {
                Ok(entries) => entries.into_iter().map(|e| Json::Str(e.path)).collect(),
                Err(error) if error.kind() == io::ErrorKind::OutOfMemory => {
                    return rpc_error(id, RpcError::Internal);
                }
                Err(_) => Vec::new(),
            };
            rpc_result(id, Json::Array(names))
        }
    }
}

fn cors_headers<W: Write>(
    resp: &mut Response<W>,
    bridge: &Bridge,
    request: &Request,
) -> io::Result<()> {
    if bridge.cors {
        if let Some(origin) = request.header("origin") {
            let ok = request
                .header("access-control-request-method")
                .map(|m| matches!(m, "GET" | "POST" | "OPTIONS"))
                .unwrap_or(true);
            if ok {
                resp.header("Access-Control-Allow-Origin", origin)?;
                if let Some(h) = request.header("access-control-request-headers") {
                    resp.header("Access-Control-Allow-Headers", h)?;
                }
                resp.header("Access-Control-Allow-Methods", "GET, POST, OPTIONS")?;
                resp.header("Access-Control-Allow-Credentials", "true")?;
            }
        }
    }
    Ok(())
}

fn send_json<W: Write>(
    resp: &mut Response<W>,
    bridge: &Bridge,
    request: &Request,
    code: u16,
    summary: &str,
    body: impl AsRef<[u8]>,
) -> io::Result<()> {
    resp.status(code, summary)?;
    cors_headers(resp, bridge, request)?;
    resp.header("Content-Type", "application/json")?;
    if request.method == Method::Options {
        resp.header("Content-Length", "0")?;
    }
    resp.end_headers()?;
    resp.body(body.as_ref())?;
    resp.finish()
}

fn error_only(error: RpcError) -> Vec<u8> {
    let mut out = Vec::with_capacity(96);
    append_rpc_error(&mut out, &Json::Null, error);
    out
}

/// uh_ubus_data_send's failure exit (ubus.c:944-952): the body could not be
/// taken -- no body at all, or more than UH_UBUS_MAX_POST_SIZE of it -- so the
/// connection is dropped (the unread suffix would otherwise be read as the next
/// request) and the client still gets a well-formed JSON-RPC parse error under
/// a 200, not an HTML page.
pub fn parse_error<W: Write>(
    bridge: &Bridge,
    request: &Request,
    resp: &mut Response<W>,
) -> io::Result<()> {
    resp.force_close();
    send_json(
        resp,
        bridge,
        request,
        200,
        "OK",
        error_only(RpcError::Parse),
    )
}

/// Entry point for any request under the ubus prefix.
pub fn handle<W: Sink>(
    bridge: &Bridge,
    prefix: &str,
    request: &Request,
    body: Option<&[u8]>,
    resp: &mut Response<W>,
) -> io::Result<()> {
    let path = request.url.split('?').next().unwrap_or("");
    let rest = &path[prefix.len()..];
    match request.method {
        Method::Options => send_json(resp, bridge, request, 200, "OK", ""),
        Method::Get => {
            if let Some(object) = rest.strip_prefix("/subscribe/") {
                return subscribe(bridge, request, resp, object);
            }
            if rest == "/list" || rest.starts_with("/list/") {
                let target = rest
                    .strip_prefix("/list")
                    .and_then(|r| r.strip_prefix('/'))
                    .filter(|s| !s.is_empty());
                let Ok(mut conn) = bridge.connect() else {
                    return send_json(
                        resp,
                        bridge,
                        request,
                        500,
                        "Ubus Protocol Error",
                        Json::Object(vec![
                            // ubus_lookup returns INVALID_ARGUMENT when
                            // ubus_start_request fails on a disconnected fd.
                            ("code".into(), Json::Int(2)),
                            ("message".into(), Json::Str("Invalid argument".into())),
                        ])
                        .to_bytes(),
                    );
                };
                match conn.lookup(target, bridge.timeout_ms) {
                    Ok(entries) => {
                        let json = if target.is_some() {
                            entries
                                .first()
                                .map(|e| signature_to_json(&e.signature))
                                .unwrap_or(Json::Object(vec![]))
                        } else {
                            Json::Object(
                                entries
                                    .into_iter()
                                    .map(|e| (e.path.clone(), signature_to_json(&e.signature)))
                                    .collect(),
                            )
                        };
                        send_json(resp, bridge, request, 200, "OK", json.to_bytes())
                    }
                    Err(error) => {
                        let code = owrt_ubus::conn::error_status(&error)
                            .unwrap_or(owrt_ubus::status::CONNECTION_FAILED);
                        send_json(
                            resp,
                            bridge,
                            request,
                            500,
                            "Ubus Protocol Error",
                            Json::Object(vec![
                                ("code".into(), Json::Int(code as i64)),
                                ("message".into(), Json::Str(owrt_ubus::status::name(code))),
                            ])
                            .to_bytes(),
                        )
                    }
                }
            } else {
                resp.status(404, "Not Found")?;
                resp.end_headers()?;
                resp.finish()
            }
        }
        Method::Post => {
            let Some(body) = body else {
                return parse_error(bridge, request, resp);
            };
            if body.len() > MAX_POST {
                return parse_error(bridge, request, resp);
            }
            // uhttpd hands the body to json_tokener_parse: trailing data after the
            // first value is ignored
            let parsed = json::parse_prefix_bytes(body).ok();
            if rest.is_empty() || rest == "/" {
                return match parsed {
                    Some(ref obj @ Json::Object(_)) => {
                        let mut out = Vec::with_capacity(128);
                        let mut state = BatchState::new(bridge);
                        state.handle_object_into(obj, true, &mut out);
                        send_json(resp, bridge, request, 200, "OK", &out)
                    }
                    Some(Json::Array(ref items)) => {
                        resp.status(200, "OK")?;
                        cors_headers(resp, bridge, request)?;
                        resp.header("Content-Type", "application/json")?;
                        resp.end_headers()?;
                        if items.is_empty() {
                            resp.body(b"[]")?;
                            resp.sink().flush()?;
                        } else {
                            let mut state = BatchState::new(bridge);
                            let mut out = Vec::with_capacity(256);
                            let last = items.len() - 1;
                            for (index, item) in items.iter().enumerate() {
                                out.clear();
                                out.push(if index == 0 { b'[' } else { b',' });
                                state.handle_object_into(item, true, &mut out);
                                if index == last {
                                    out.push(b']');
                                }
                                // One reply at a time: a blocked HTTP writer stops evaluating
                                // later RPCs instead of materialising a batch-sized response.
                                resp.body(&out)?;
                                resp.sink().flush()?;
                                if out.capacity() > 32 * 1024 {
                                    out = Vec::with_capacity(256);
                                }
                            }
                        }
                        resp.finish()
                    }
                    _ => send_json(
                        resp,
                        bridge,
                        request,
                        200,
                        "OK",
                        error_only(RpcError::Parse),
                    ),
                };
            }
            if let Some(object) = rest.strip_prefix("/call/") {
                let sid = request
                    .header("authorization")
                    .and_then(|a| {
                        a.get(..7)
                            .filter(|prefix| prefix.eq_ignore_ascii_case("Bearer "))
                            .map(|_| &a[7..])
                    })
                    .unwrap_or(DEFAULT_SID);
                let mut out = Vec::with_capacity(128);
                match parsed {
                    Some(ref obj @ Json::Object(_)) => {
                        let id = rpc_id_ref(Some(obj));
                        if obj.get("jsonrpc").and_then(Json::as_str) != Some("2.0") {
                            append_rpc_error(&mut out, id, RpcError::Parse);
                        } else if let Some(method) = obj.get("method").and_then(Json::as_str) {
                            let empty = Json::Object(vec![]);
                            let args = obj.get("params").unwrap_or(&empty);
                            let mut state = BatchState::new(bridge);
                            state.do_call_into(
                                CallSpec {
                                    id,
                                    sid,
                                    object,
                                    function: method,
                                    args,
                                    legacy: false,
                                },
                                &mut out,
                            );
                        } else {
                            append_rpc_error(&mut out, id, RpcError::Parse);
                        }
                    }
                    _ => append_rpc_error(&mut out, &Json::Null, RpcError::Parse),
                };
                return send_json(resp, bridge, request, 200, "OK", &out);
            }
            resp.status(404, "Not Found")?;
            resp.end_headers()?;
            resp.finish()
        }
        _ => resp.error(400, "Bad Request", Some("Invalid Request")),
    }
}

fn subscribe<W: Sink>(
    bridge: &Bridge,
    request: &Request,
    resp: &mut Response<W>,
    object: &str,
) -> io::Result<()> {
    use owrt_ubus::sys::{poll_fds, PollFd, POLLERR, POLLHUP, POLLIN};
    use owrt_ubus::{attr, status, ty, Incoming};
    // A subscription owns its socket until the HTTP client disconnects. It
    // must never return a registered subscriber to the ordinary request pool.
    let mut conn = Connection::connect(bridge.socket.as_deref())?;
    let sid = request
        .header("authorization")
        .and_then(|value| {
            value
                .get(..7)
                .filter(|prefix| prefix.eq_ignore_ascii_case("Bearer "))
                .map(|_| &value[7..])
        })
        .unwrap_or(DEFAULT_SID);
    let error = |code: i32, message: String| {
        Json::Object(vec![
            ("code".into(), Json::Int(code as i64)),
            ("message".into(), Json::Str(message)),
        ])
        .to_bytes()
    };
    if !bridge.noauth && !allowed(&mut conn, bridge, sid, object, ":subscribe") {
        return send_json(
            resp,
            bridge,
            request,
            200,
            "OK",
            error(-13, "Permission denied".into()),
        );
    }
    let subscriber = match conn.add_anonymous_object(bridge.timeout_ms) {
        Ok(id) => id,
        Err(_) => {
            return send_json(
                resp,
                bridge,
                request,
                200,
                "OK",
                error(status::UNKNOWN_ERROR, status::name(status::UNKNOWN_ERROR)),
            )
        }
    };
    let target = match conn.lookup_id(object, bridge.timeout_ms) {
        Ok(target) => target,
        Err(_) => {
            return send_json(
                resp,
                bridge,
                request,
                200,
                "OK",
                error(status::NOT_FOUND, status::name(status::NOT_FOUND)),
            )
        }
    };
    if conn
        .subscribe(subscriber, target, bridge.timeout_ms)
        .is_err()
    {
        return send_json(
            resp,
            bridge,
            request,
            200,
            "OK",
            error(status::UNKNOWN_ERROR, status::name(status::UNKNOWN_ERROR)),
        );
    }
    resp.status(200, "OK")?;
    cors_headers(resp, bridge, request)?;
    resp.header("Content-Type", "text/event-stream")?;
    resp.end_headers()?;
    if bridge.events_retry != 0 {
        resp.body(format!("retry: {}\n", bridge.events_retry).as_bytes())?;
    }
    resp.sink().flush()?;
    let mut sse_buf = Vec::with_capacity(256);
    loop {
        // Drain queued notifications before waiting on the descriptors.
        while let Some(incoming) = conn.next_incoming(0)? {
            match incoming {
                Incoming::Invoke(req) if req.objid == subscriber => {
                    sse_buf.clear();
                    sse_buf.extend_from_slice(b"event: ");
                    sse_buf.extend_from_slice(req.method.as_bytes());
                    sse_buf.extend_from_slice(b"\ndata: ");
                    if append_fields_json(&req.data, &mut sse_buf).is_err() {
                        conn.reply_status(&req, status::INVALID_ARGUMENT, None)?;
                        conn.recycle_request(req);
                        continue;
                    }
                    sse_buf.extend_from_slice(b"\n\n");
                    resp.body(&sse_buf)?;
                    resp.sink().flush()?;
                    conn.reply_status(&req, status::OK, None)?;
                    conn.recycle_request(req);
                    if sse_buf.capacity() > 32 * 1024 {
                        sse_buf = Vec::with_capacity(256);
                    }
                }
                Incoming::Other(message) if message.header.ty == ty::UNSUBSCRIBE => {
                    let attrs = message.attrs();
                    if attrs[attr::OBJID as usize].and_then(|a| a.as_u32()) == Some(subscriber) {
                        return resp.finish();
                    }
                }
                _ => {}
            }
        }
        const POLLRDHUP: i16 = 0x2000;
        let mut fds = [
            PollFd {
                fd: conn.as_raw_fd(),
                events: POLLIN,
                revents: 0,
            },
            PollFd {
                fd: resp.sink().fd(),
                events: POLLRDHUP,
                revents: 0,
            },
        ];
        poll_fds(&mut fds, -1)?;
        if fds[1].revents & (POLLRDHUP | POLLHUP | POLLERR) != 0 {
            return Err(io::Error::new(
                io::ErrorKind::ConnectionAborted,
                "subscriber disconnected",
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use owrt_ubus::convert::fields_to_json;

    #[test]
    fn non_object_call_params_never_reach_ubus_invoke() {
        use owrt_ubus::{attr, ty, Header};
        use std::io::Read;
        use std::os::unix::net::UnixListener;
        use std::time::Duration;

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
        let dir =
            std::env::temp_dir().join(format!("httpd-params-{}-{unique}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let fixture = Fixture(dir);
        let path = fixture.0.join("bus.sock");
        let listener = UnixListener::bind(&path).unwrap();
        let worker = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let send = |socket: &mut std::os::unix::net::UnixStream,
                        header: Header,
                        body: &mut BlobBuf| {
                socket.write_all(&header.encode()).unwrap();
                socket.write_all(body.as_bytes()).unwrap();
            };
            send(
                &mut socket,
                Header {
                    ty: ty::HELLO,
                    seq: 0,
                    peer: 123,
                },
                &mut BlobBuf::new(),
            );
            let mut invokes = 0;
            loop {
                let mut prefix = [0u8; 12];
                match socket.read_exact(&mut prefix) {
                    Ok(()) => {}
                    Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => break,
                    Err(error) => panic!("mock ubus receive: {error}"),
                }
                let header = Header::decode(prefix[..8].try_into().unwrap()).unwrap();
                let length = u32::from_be_bytes(prefix[8..].try_into().unwrap()) & 0x00ff_ffff;
                let mut body = vec![0; blob::pad4(length as usize) - 4];
                socket.read_exact(&mut body).unwrap();
                if header.ty == ty::LOOKUP {
                    let mut data = BlobBuf::new();
                    data.put_string(attr::OBJPATH, "test")
                        .put_u32(attr::OBJID, 42);
                    send(
                        &mut socket,
                        Header {
                            ty: ty::DATA,
                            ..header
                        },
                        &mut data,
                    );
                } else {
                    assert_eq!(header.ty, ty::INVOKE);
                    invokes += 1;
                    if blob::iter(&body)
                        .find(|field| field.id == attr::METHOD)
                        .and_then(|field| field.as_str())
                        == Some("timeout")
                    {
                        // Keep the transport open without answering; the
                        // real connection deadline must produce the RPC code.
                        continue;
                    }
                }
                let mut status = BlobBuf::new();
                status.put_u32(attr::STATUS, 0);
                send(
                    &mut socket,
                    Header {
                        ty: ty::STATUS,
                        ..header
                    },
                    &mut status,
                );
            }
            invokes
        });
        let mut bridge = Bridge {
            socket: Some(path.to_str().unwrap().into()),
            noauth: true,
            cors: false,
            timeout_ms: 1000,
            events_retry: 0,
            record_calls: true,
            idle: Mutex::new(Vec::new()),
            calls: Mutex::default(),
        };
        for args in [
            Json::Null,
            Json::Bool(true),
            Json::Int(7),
            Json::Float(1.5),
            Json::Str("scalar".into()),
            Json::Array(vec![]),
            Json::Object(vec![(
                "ubus_rpc_session".into(),
                Json::Str("injected".into()),
            )]),
        ] {
            let response = do_call(
                &bridge,
                Json::Int(9),
                DEFAULT_SID,
                "test",
                "method",
                &args,
                false,
            )
            .into_bytes();
            assert_eq!(response, br#"{"jsonrpc":"2.0","id":9,"error":{"code":-32602,"message":"Invalid parameters"}}"#);
        }
        assert!(bridge.call_inventory().is_empty());
        let response = do_call(
            &bridge,
            Json::Int(10),
            DEFAULT_SID,
            "test",
            "method",
            &Json::Object(vec![]),
            false,
        )
        .into_bytes();
        assert_eq!(response, br#"{"jsonrpc":"2.0","id":10,"result":null}"#);
        assert_eq!(bridge.call_inventory(), "test method 1\n");
        bridge.timeout_ms = 100;
        let response = do_call(
            &bridge,
            Json::Int(11),
            DEFAULT_SID,
            "test",
            "timeout",
            &Json::Object(vec![]),
            false,
        )
        .into_bytes();
        assert_eq!(response, br#"{"jsonrpc":"2.0","id":11,"error":{"code":-32003,"message":"ubus request timed out"}}"#);
        drop(bridge);
        assert_eq!(
            worker.join().unwrap(),
            2,
            "only the valid objects may invoke ubus"
        );
    }

    #[test]
    fn diagnostic_inventory_bounds_names_and_keys_but_keeps_counting() {
        let mut stats = CallStats::<2, 6>::default();
        stats.record("b", "go");
        stats.record("too", "long");
        stats.record("a", "go");
        stats.record("", "");
        stats.record("b", "go");
        assert_eq!(stats.inventory(), "a go 1\nb go 2\n# omitted_calls 2\n");
    }

    #[test]
    fn list_validates_whole_array_then_looks_up_each_distinct_path_once() {
        let id = Json::Int(7);
        let invalid = rpc_error(id.clone(), RpcError::Params).into_bytes();
        let repeated = Json::Str("missing".into());
        for paths in [
            vec![repeated.clone(), Json::Int(3)],
            vec![repeated.clone(); MAX_LIST_PATHS + 1],
        ] {
            let got = list_response(
                id.clone(),
                Some(&Json::Array(paths)),
                |_| panic!("invalid parameters must not start a lookup"),
                1,
                0,
            );
            assert_eq!(got.into_bytes(), invalid);
        }
        let mut paths = vec![repeated; MAX_LIST_PATHS - 1];
        paths.push(Json::Str("other".into()));
        let mut looked_up = Vec::new();
        let got = list_response(
            id,
            Some(&Json::Array(paths)),
            |p| {
                looked_up.push(p.unwrap().to_owned());
                Err(io::ErrorKind::NotFound.into())
            },
            1,
            0,
        );
        assert_eq!(looked_up, ["missing", "other"]);
        assert_eq!(got.into_bytes(), br#"{"jsonrpc":"2.0","id":7,"result":{}}"#);
    }

    #[test]
    fn list_limits_never_publish_a_prefix_or_false_empty_success() {
        let id = Json::Int(7);
        let internal = rpc_error(id.clone(), RpcError::Internal).into_bytes();
        let params = Json::Array(vec![
            Json::Str("a".into()),
            Json::Str("a".into()),
            Json::Str("b".into()),
        ]);
        let lookup = |path: Option<&str>| {
            Ok(vec![owrt_ubus::LookupEntry {
                path: path.unwrap().to_owned(),
                id: 1,
                signature: vec![],
            }])
        };
        let result = |count, bytes| {
            list_response(id.clone(), Some(&params), lookup, count, bytes).into_bytes()
        };
        assert_eq!(
            result(2, 2),
            br#"{"jsonrpc":"2.0","id":7,"result":{"a":{},"b":{}}}"#
        );
        assert_eq!(result(1, 2), internal);
        assert_eq!(result(2, 1), internal);
        for params in [None, Some(&params)] {
            let failure = list_response(
                id.clone(),
                params,
                |_| Err(io::ErrorKind::OutOfMemory.into()),
                2,
                2,
            );
            assert_eq!(failure.into_bytes(), internal);
        }
        let missing = list_response(
            id,
            Some(&params),
            |_| Err(io::ErrorKind::NotFound.into()),
            2,
            2,
        );
        assert_eq!(
            missing.into_bytes(),
            br#"{"jsonrpc":"2.0","id":7,"result":{}}"#
        );
    }

    #[test]
    fn overly_nested_ubus_reply_returns_rpc_error_without_partial_json() {
        let mut fields = BlobBuf::new();
        let mut cookies = Vec::new();
        for _ in 0..65 {
            cookies.push(fields.msg_open_table("a"));
        }
        fields.msg_u32("value", 7);
        for cookie in cookies.into_iter().rev() {
            fields.msg_close(cookie);
        }
        let mut data = BlobBuf::new();
        data.put(owrt_ubus::attr::DATA, fields.payload());
        let reply = owrt_ubus::Reply {
            status: 0,
            data: vec![data.into_payload()],
            fd: None,
        };
        for legacy in [false, true] {
            assert_eq!(
                rpc_call_result(Json::Int(1), legacy, &reply).into_bytes(),
                rpc_error(Json::Int(1), RpcError::Internal).into_bytes()
            );
        }
    }

    #[test]
    fn rpc_envelopes_preserve_bytes_ids_errors_and_batch_order() {
        let result = rpc_result(
            Json::Bytes(b"id\xff\"".to_vec()),
            Json::Array(vec![Json::Int(0), Json::Bytes(b"a\n\x80".to_vec())]),
        );
        let expected = b"{\"jsonrpc\":\"2.0\",\"id\":\"id\xff\\\"\",\"result\":[0,\"a\\n\x80\"]}";
        let mut prefixed = b"prefix".to_vec();
        result.append_to(&mut prefixed);
        assert_eq!(&prefixed[..6], b"prefix");
        assert_eq!(&prefixed[6..], expected);
        assert_eq!(result.into_bytes(), expected);

        let failure = rpc_error(Json::Null, RpcError::Parse);
        assert_eq!(
            rpc_error(Json::Null, RpcError::Parse).into_bytes(),
            br#"{"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"Parse error"}}"#
        );
        let collect = |items: Vec<RpcResponse>| {
            let mut out = Vec::new();
            rpc_batch(items.into_iter(), |bytes| {
                out.extend_from_slice(bytes);
                Ok(())
            })
            .unwrap();
            out
        };
        assert_eq!(collect(vec![]), b"[]");
        let batch = collect(vec![rpc_result(Json::Int(1), Json::Null), failure]);
        assert_eq!(batch,
                   br#"[{"jsonrpc":"2.0","id":1,"result":null},{"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"Parse error"}}]"#);
        let large = rpc_result(
            Json::Array(vec![Json::Bool(true)]),
            Json::Str("x".repeat(8192)),
        );
        let parsed = json::parse_bytes(&large.into_bytes()).unwrap();
        assert_eq!(parsed.get("id"), Some(&Json::Array(vec![Json::Bool(true)])));
        assert_eq!(
            parsed.get("result").and_then(Json::as_str),
            Some("x".repeat(8192).as_str())
        );
    }

    #[test]
    fn call_envelopes_preserve_status_empty_data_and_wire_bytes() {
        use owrt_ubus::{attr, Reply};
        let id = Json::Array(vec![Json::Bytes(b"id\xff\"".to_vec()), Json::Int(-3)]);
        let mut fields = BlobBuf::new();
        fields.msg_string_bytes("raw", b"a\xff\n");
        let mut data = BlobBuf::new();
        data.put(attr::DATA, fields.payload());
        let mut malformed = BlobBuf::new();
        malformed.put(attr::DATA, &[0]);
        for payloads in [
            vec![],
            vec![data.into_payload()],
            vec![malformed.into_payload()],
        ] {
            for status in [0, owrt_ubus::status::PERMISSION_DENIED] {
                for legacy in [false, true] {
                    let reply = Reply {
                        status,
                        data: payloads.clone(),
                        fd: None,
                    };
                    let fields = reply.fields();
                    let has_data = !fields.is_empty();
                    let expected = if !legacy && status != 0 {
                        RpcResponse::Json {
                            id: id.clone(),
                            error: true,
                            value: Json::Object(vec![
                                ("code".into(), Json::Int(status as i64)),
                                ("message".into(), Json::Str(owrt_ubus::status::name(status))),
                            ]),
                        }
                    } else if legacy {
                        let mut result = vec![Json::Int(status as i64)];
                        if has_data {
                            result.push(fields_to_json(&fields).unwrap());
                        }
                        rpc_result(id.clone(), Json::Array(result))
                    } else {
                        rpc_result(
                            id.clone(),
                            if has_data {
                                fields_to_json(&fields).unwrap()
                            } else {
                                Json::Null
                            },
                        )
                    }
                    .into_bytes();
                    let response = rpc_call_result(id.clone(), legacy, &reply);
                    let mut appended = b"prefix".to_vec();
                    response.append_to(&mut appended);
                    assert_eq!(&appended[6..], expected);
                    assert_eq!(response.into_bytes(), expected);
                }
            }
        }
        // A large DATA value that contains no valid fields renders briefly;
        // the initial estimate must not reserve its entire received size.
        let mut malformed = BlobBuf::new();
        malformed.put(attr::DATA, &vec![0; 128 * 1024]);
        let bytes = rpc_call_result(
            Json::Null,
            false,
            &Reply {
                status: 0,
                data: vec![malformed.into_payload()],
                fd: None,
            },
        )
        .into_bytes();
        assert_eq!(bytes, br#"{"jsonrpc":"2.0","id":null,"result":{}}"#);
        assert!(bytes.capacity() <= 32 * 1024);
        // The encoded fast path returns its original allocation to the caller.
        let response = rpc_call_result(
            Json::Int(1),
            true,
            &Reply {
                status: 0,
                data: vec![],
                fd: None,
            },
        );
        let RpcResponse::Encoded(ref bytes) = response else {
            panic!("call not encoded")
        };
        let allocation = bytes.as_ptr();
        let returned = response.into_bytes();
        assert_eq!(returned.as_ptr(), allocation);
    }

    #[test]
    fn a_failed_batch_writer_stops_before_executing_the_next_rpc() {
        let never = std::iter::once_with(|| panic!("RPC ran after opening write failed"));
        assert!(rpc_batch(never, |_| Err(io::Error::from(io::ErrorKind::BrokenPipe))).is_err());
        let mut handled = 0;
        let responses = (0..100).map(|id| {
            handled += 1;
            rpc_result(Json::Int(id), Json::Str("x".repeat(32768)))
        });
        let mut writes = 0;
        let result = rpc_batch(responses, |_| {
            writes += 1;
            if writes == 2 {
                Err(io::Error::from(io::ErrorKind::BrokenPipe))
            } else {
                Ok(())
            }
        });
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::BrokenPipe);
        assert_eq!(handled, 1);
    }

    #[test]
    fn batch_reuses_connection_caches_ids_and_handles_restart_disappear_and_not_found() {
        use owrt_ubus::{attr, status, ty, Header};
        use std::io::Read;
        use std::os::unix::net::UnixListener;
        use std::time::Duration;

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
        let dir = std::env::temp_dir().join(format!("httpd-batch-{}-{unique}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let fixture = Fixture(dir);
        let path = fixture.0.join("bus.sock");
        let listener = UnixListener::bind(&path).unwrap();

        let worker = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let send = |socket: &mut std::os::unix::net::UnixStream,
                        header: Header,
                        body: &mut BlobBuf| {
                socket.write_all(&header.encode()).unwrap();
                socket.write_all(body.as_bytes()).unwrap();
            };
            send(
                &mut socket,
                Header {
                    ty: ty::HELLO,
                    seq: 0,
                    peer: 7,
                },
                &mut BlobBuf::new(),
            );
            let mut session_lookups = 0usize;
            let mut uci_lookups = 0usize;
            let mut uci_id: Option<u32> = Some(100);
            let mut invokes: Vec<(u32, String)> = Vec::new();
            loop {
                let mut prefix = [0u8; 12];
                match socket.read_exact(&mut prefix) {
                    Ok(()) => {}
                    Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => break,
                    Err(e) => panic!("mock ubus receive: {e}"),
                }
                let header = Header::decode(prefix[..8].try_into().unwrap()).unwrap();
                let length = u32::from_be_bytes(prefix[8..].try_into().unwrap()) & 0x00ff_ffff;
                let mut body = vec![0; blob::pad4(length as usize) - 4];
                socket.read_exact(&mut body).unwrap();
                if header.ty == ty::LOOKUP {
                    let target = blob::iter(&body)
                        .find(|f| f.id == attr::OBJPATH)
                        .and_then(|f| f.as_str())
                        .unwrap_or("");
                    let resolved = match target {
                        "session" => {
                            session_lookups += 1;
                            Some(10)
                        }
                        "uci" => {
                            uci_lookups += 1;
                            uci_id
                        }
                        _ => None,
                    };
                    if let Some(id) = resolved {
                        let mut data = BlobBuf::new();
                        data.put_string(attr::OBJPATH, target)
                            .put_u32(attr::OBJID, id);
                        send(
                            &mut socket,
                            Header {
                                ty: ty::DATA,
                                ..header
                            },
                            &mut data,
                        );
                        let mut st = BlobBuf::new();
                        st.put_u32(attr::STATUS, status::OK as u32);
                        send(
                            &mut socket,
                            Header {
                                ty: ty::STATUS,
                                ..header
                            },
                            &mut st,
                        );
                    } else {
                        let mut st = BlobBuf::new();
                        st.put_u32(attr::STATUS, status::NOT_FOUND as u32);
                        send(
                            &mut socket,
                            Header {
                                ty: ty::STATUS,
                                ..header
                            },
                            &mut st,
                        );
                    }
                } else {
                    assert_eq!(header.ty, ty::INVOKE);
                    let method = blob::iter(&body)
                        .find(|f| f.id == attr::METHOD)
                        .and_then(|f| f.as_str())
                        .unwrap_or("")
                        .to_owned();
                    invokes.push((header.peer, method.clone()));
                    if header.peer == 10 && method == "access" {
                        let mut fields = BlobBuf::new();
                        fields.msg_bool("access", true);
                        let mut data = BlobBuf::new();
                        data.put(attr::DATA, fields.payload());
                        send(
                            &mut socket,
                            Header {
                                ty: ty::DATA,
                                ..header
                            },
                            &mut data,
                        );
                        let mut st = BlobBuf::new();
                        st.put_u32(attr::STATUS, status::OK as u32);
                        send(
                            &mut socket,
                            Header {
                                ty: ty::STATUS,
                                ..header
                            },
                            &mut st,
                        );
                        continue;
                    }
                    let code = match (header.peer, method.as_str()) {
                        (100, "get") => status::OK,
                        (100, "missing_key") => status::NOT_FOUND,
                        (100, "after_restart") => {
                            // Simulate uci restarting with a new ID 200.
                            uci_id = Some(200);
                            status::NOT_FOUND
                        }
                        (200, "after_restart") => status::OK,
                        (200, "after_remove") => {
                            // Simulate uci disappearing completely.
                            uci_id = None;
                            status::NOT_FOUND
                        }
                        _ => status::NOT_FOUND,
                    };
                    if code == status::OK {
                        let mut fields = BlobBuf::new();
                        fields.msg_u32("id", header.peer);
                        let mut data = BlobBuf::new();
                        data.put(attr::DATA, fields.payload());
                        send(
                            &mut socket,
                            Header {
                                ty: ty::DATA,
                                ..header
                            },
                            &mut data,
                        );
                    }
                    let mut st = BlobBuf::new();
                    st.put_u32(attr::STATUS, code as u32);
                    send(
                        &mut socket,
                        Header {
                            ty: ty::STATUS,
                            ..header
                        },
                        &mut st,
                    );
                }
            }
            (session_lookups, uci_lookups, invokes)
        });

        let bridge = Bridge {
            socket: Some(path.to_str().unwrap().into()),
            noauth: false,
            cors: false,
            timeout_ms: 1000,
            events_retry: 0,
            record_calls: false,
            idle: Mutex::new(Vec::new()),
            calls: Mutex::default(),
        };
        let batch = json::parse(
            r#"[
                {"jsonrpc":"2.0","id":1,"method":"call","params":["sid","uci","get",{}]},
                {"jsonrpc":"2.0","id":2,"method":"call","params":["sid","uci","get",{}]},
                {"jsonrpc":"2.0","id":3,"method":"call","params":["sid","uci","missing_key",{}]},
                {"jsonrpc":"2.0","id":4,"method":"call","params":["sid","uci","after_restart",{}]},
                {"jsonrpc":"2.0","id":5,"method":"call","params":["sid","uci","after_remove",{}]}
            ]"#,
        )
        .unwrap();
        let Json::Array(items) = batch else {
            unreachable!()
        };
        let mut results = Vec::new();
        {
            let mut state = BatchState::new(&bridge);
            let mut out = Vec::new();
            for item in &items {
                out.clear();
                state.handle_object_into(item, true, &mut out);
                results.push(String::from_utf8(out.clone()).unwrap());
            }
        }
        assert_eq!(
            results[0],
            r#"{"jsonrpc":"2.0","id":1,"result":[0,{"id":100}]}"#
        );
        assert_eq!(
            results[1],
            r#"{"jsonrpc":"2.0","id":2,"result":[0,{"id":100}]}"#
        );
        // Method returned UBUS_STATUS_NOT_FOUND while object ID stayed 100: no duplicate invoke.
        assert_eq!(results[2], r#"{"jsonrpc":"2.0","id":3,"result":[4]}"#);
        // Object restarted from 100 -> 200: refreshed and retried once, succeeded on 200.
        assert_eq!(
            results[3],
            r#"{"jsonrpc":"2.0","id":4,"result":[0,{"id":200}]}"#
        );
        // Object disappeared completely: re-lookup failed, returned Object not found (-32000).
        assert_eq!(
            results[4],
            r#"{"jsonrpc":"2.0","id":5,"error":{"code":-32000,"message":"Object not found"}}"#
        );

        drop(bridge);
        let (session_lookups, uci_lookups, invokes) = worker.join().unwrap();
        // Session looked up ONCE across all 5 authenticated calls.
        assert_eq!(session_lookups, 1);
        // uci looked up on initial call (1) + NOT_FOUND verification on items 3, 4, 5 (3) = 4;
        // item 2 hit cache with zero extra lookup.
        assert_eq!(uci_lookups, 4);
        // missing_key was invoked exactly ONCE (not double-invoked after same-ID re-lookup).
        assert_eq!(
            invokes.iter().filter(|(_, m)| m == "missing_key").count(),
            1
        );
    }
}
