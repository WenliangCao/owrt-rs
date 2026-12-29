//! Per-CGI connection. The transport is never retried, especially after
//! ambiguous mutation failures. No client-supplied values appear in errors.

use owrt_ubus::{Connection, conn, convert, json::Json, status};
use std::time::{Duration, Instant};

pub type Rpc<T> = Result<T, i32>;

pub fn object<const N: usize>(pairs: [(&str, Json); N]) -> Json {
    Json::Object(
        pairs
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect(),
    )
}

pub fn string(value: impl Into<String>) -> Json {
    Json::Str(value.into())
}

/// A successful file.exec RPC can still report a failed command.
pub fn command_succeeded(reply: &Json) -> bool {
    reply.get("code") == Some(&Json::Int(0))
}

#[test]
fn command_requires_an_explicit_zero_exit_status() {
    assert!(command_succeeded(&object([("code", Json::Int(0))])));
    for reply in [
        object([]),
        object([("code", Json::Int(1))]),
        object([("code", string("0"))]),
        Json::Null,
    ] {
        assert!(!command_succeeded(&reply));
    }
}

pub trait Call {
    fn call(&mut self, object: &str, method: &str, args: Json) -> Rpc<Json>;
}

pub struct Bus {
    connection: Connection,
    until: Instant,
    id_cache: Vec<(String, u32)>,
}
impl Bus {
    pub fn connect() -> Rpc<Self> {
        let until = Instant::now() + Duration::from_secs(60);
        let connection = Connection::connect(None).map_err(|_| status::CONNECTION_FAILED)?;
        Ok(Self {
            connection,
            until,
            id_cache: Vec::new(),
        })
    }

    fn budget(&self) -> Rpc<i32> {
        let ms = self
            .until
            .saturating_duration_since(Instant::now())
            .as_millis();
        if ms == 0 {
            Err(status::TIMEOUT)
        } else {
            Ok(ms.min(30_000) as i32)
        }
    }

    fn lookup_cached(&mut self, object: &str) -> Rpc<(u32, bool)> {
        if let Some((_, id)) = self.id_cache.iter().find(|(name, _)| name == object) {
            return Ok((*id, true));
        }
        let timeout = self.budget()?;
        let id = self
            .connection
            .lookup_id(object, timeout)
            .map_err(transport)?;
        if self.id_cache.len() < 32 {
            self.id_cache.push((object.to_owned(), id));
        }
        Ok((id, false))
    }

    fn refresh_id(&mut self, object: &str, old_id: u32) -> Rpc<Option<u32>> {
        self.id_cache.retain(|(name, _)| name != object);
        let timeout = self.budget()?;
        match self.connection.lookup_id(object, timeout) {
            Ok(new_id) => {
                if self.id_cache.len() < 32 {
                    self.id_cache.push((object.to_owned(), new_id));
                }
                // Only retry if ubusd moved the object to a different ID; if
                // new_id == old_id, the handler itself returned NOT_FOUND.
                Ok((new_id != old_id).then_some(new_id))
            }
            Err(_) => Ok(None),
        }
    }

    pub fn list(&mut self, path: Option<&str>) -> Rpc<Vec<conn::LookupEntry>> {
        let timeout = self.budget()?;
        self.connection.lookup(path, timeout).map_err(transport)
    }
}

fn transport(err: std::io::Error) -> i32 {
    conn::error_status(&err).unwrap_or(status::CONNECTION_FAILED)
}

impl Call for Bus {
    fn call(&mut self, object: &str, method: &str, args: Json) -> Rpc<Json> {
        let (mut id, from_cache) = self.lookup_cached(object)?;
        let payload = convert::object_to_payload(&args);
        let timeout = self.budget()?;
        let mut reply = self
            .connection
            .invoke_status(id, method, &payload, timeout)
            .map_err(transport)?;
        if reply.status == status::NOT_FOUND
            && from_cache
            && let Some(new_id) = self.refresh_id(object, id)?
        {
            id = new_id;
            let timeout = self.budget()?;
            reply = self
                .connection
                .invoke_status(id, method, &payload, timeout)
                .map_err(transport)?;
        }
        if reply.status != 0 {
            return Err(reply.status);
        }
        if reply.data.is_empty() {
            return Ok(Json::Null);
        }
        convert::fields_to_json(&reply.fields_view()).map_err(|_| status::PARSE_ERROR)
    }
}
