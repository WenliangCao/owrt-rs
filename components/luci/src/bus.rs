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

pub trait Call {
    fn call(&mut self, object: &str, method: &str, args: Json) -> Rpc<Json>;
}

pub struct Bus {
    connection: Connection,
    until: Instant,
}
impl Bus {
    pub fn connect() -> Rpc<Self> {
        let until = Instant::now() + Duration::from_secs(60);
        let connection = Connection::connect(None).map_err(|_| status::CONNECTION_FAILED)?;
        Ok(Self { connection, until })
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
        let timeout = self.budget()?;
        let id = self
            .connection
            .lookup_id(object, timeout)
            .map_err(transport)?;
        let payload = convert::object_to_payload(&args);
        let timeout = self.budget()?;
        let reply = self
            .connection
            .invoke_status(id, method, &payload, timeout)
            .map_err(transport)?;
        if reply.status != 0 {
            return Err(reply.status);
        }
        if reply.data.is_empty() {
            return Ok(Json::Null);
        }
        convert::fields_to_json(&reply.fields_view()).map_err(|_| status::PARSE_ERROR)
    }
}
