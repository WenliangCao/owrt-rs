//! Build procd's wire data directly. There is no shell namespace, JSON
//! round trip, or invocation of the ubus CLI in the registration path.

use crate::catalog::Spec;
use owrt_ubus::{
    BlobBuf, Connection, blob::MsgCookie, convert, json::Json, msg::MAX_MSGLEN, service,
};
use owrt_uci::validate::Field;
use std::io::{self, Error};
use std::time::{Duration, Instant};

pub fn strings(out: &mut BlobBuf, key: &str, values: &[&str]) {
    let a = out.msg_open_array(key);
    for value in values {
        out.msg_string("", value);
    }
    out.msg_close(a);
}

pub fn raw_request(object: &str, method: &str, args: &BlobBuf) -> io::Result<owrt_ubus::Reply> {
    if args.payload().len() >= MAX_MSGLEN {
        return Err(Error::other("request exceeds ubus limit"));
    }
    let timeout = Duration::from_secs(if method == "list" { 2 } else { 30 });
    let deadline = Instant::now() + timeout;
    let mut bus = Connection::connect_timeout(None, timeout)?;
    let id = bus.lookup_id_until(object, deadline)?;
    let left = deadline
        .saturating_duration_since(Instant::now())
        .as_millis();
    if left == 0 {
        return Err(io::ErrorKind::TimedOut.into());
    }
    bus.invoke_status(id, method, args.payload(), left as i32)
}

pub fn request(object: &str, method: &str, args: &BlobBuf) -> io::Result<Json> {
    let reply = raw_request(object, method, args)?;
    if reply.status == owrt_ubus::status::NOT_FOUND {
        return Err(io::ErrorKind::NotFound.into());
    }
    if reply.status != 0 {
        return Err(Error::other(format!(
            "ubus {object}.{method}: status {}",
            reply.status
        )));
    }
    convert::fields_to_json(&reply.fields_view())
        .map_err(|_| Error::other("invalid service response"))
}

pub struct Schema {
    pub package: &'static str,
    pub section: &'static str,
    pub fields: &'static [&'static str],
}
impl Schema {
    fn append(&self, out: &mut BlobBuf) -> io::Result<()> {
        let names = self
            .fields
            .iter()
            .map(|s| {
                Field::parse(s.as_bytes())
                    .and_then(|f| f.registered_description())
                    .ok_or_else(|| Error::other("invalid built-in rule"))
            })
            .collect::<io::Result<Vec<_>>>()?;
        let rows: Vec<_> = names
            .iter()
            .map(|(k, v)| (k.as_ref(), v.as_ref()))
            .collect();
        service::append_validator(out, self.package, self.section, &rows)
    }
}

pub struct Registration {
    buf: BlobBuf,
    instances: MsgCookie,
    sequence: usize,
    trace: bool,
    spec: Spec,
    triggers: Vec<Trigger>,
    schemas: Vec<&'static Schema>,
}

struct Trigger {
    event: String,
    delay_ms: u32,
    test: Option<(&'static str, String)>,
    command: Vec<String>,
}

impl Registration {
    pub fn new(spec: Spec, script: &str, trace: bool) -> Self {
        let mut buf = BlobBuf::new();
        buf.msg_string("name", spec.name)
            .msg_string("script", script);
        let instances = buf.msg_open_table("instances");
        Self {
            buf,
            instances,
            sequence: 0,
            trace,
            spec,
            triggers: vec![],
            schemas: vec![],
        }
    }

    pub fn instance(
        &mut self,
        name: &str,
        command: &[&str],
        extra: impl FnOnce(&mut BlobBuf),
    ) -> io::Result<()> {
        self.ordered_instance(name, command, |_| {}, extra)
    }

    pub fn ordered_instance(
        &mut self,
        name: &str,
        command: &[&str],
        before: impl FnOnce(&mut BlobBuf),
        extra: impl FnOnce(&mut BlobBuf),
    ) -> io::Result<()> {
        if name.len() > u16::MAX as usize
            || name.contains('\0')
            || command.is_empty()
            || command
                .iter()
                .any(|s| s.contains('\0') || s.len() > MAX_MSGLEN)
        {
            return Err(Error::other("invalid service instance"));
        }
        self.sequence += 1;
        let generated;
        let name = if name.is_empty() {
            generated = format!("instance{}", self.sequence);
            &generated
        } else {
            name
        };
        let instance = self.buf.msg_open_table(name);
        if self.trace {
            self.buf.msg_bool("trace", true);
        }
        before(&mut self.buf);
        strings(&mut self.buf, "command", command);
        extra(&mut self.buf);
        self.buf.msg_close(instance);
        if self.buf.payload().len() >= MAX_MSGLEN {
            return Err(Error::other("too many service instances"));
        }
        Ok(())
    }
    pub fn validator(&mut self, schema: &'static Schema) {
        self.schemas.push(schema);
    }
    pub fn trigger(
        &mut self,
        event: &'static str,
        test: Option<(&'static str, &str)>,
        command: Vec<String>,
    ) {
        self.triggers.push(Trigger {
            event: event.to_owned(),
            delay_ms: 1000,
            test: test.map(|(key, value)| (key, value.to_owned())),
            command,
        });
    }
    pub fn raw(&mut self, event: String, delay_ms: u32, command: Vec<String>) {
        self.triggers.push(Trigger {
            event,
            delay_ms,
            test: None,
            command,
        });
    }
    pub fn reload(&mut self, packages: &[&str]) {
        for package in packages {
            self.trigger(
                "config.change",
                Some(("package", package)),
                vec![self.spec.path(), "reload".into()],
            );
        }
    }

    pub fn finish(mut self) -> io::Result<BlobBuf> {
        let b = &mut self.buf;
        b.msg_close(self.instances);
        let triggers = b.msg_open_array("triggers");
        for t in self.triggers {
            let item = b.msg_open_array("");
            b.msg_string("", &t.event);
            let expression = b.msg_open_array("");
            if let Some((key, value)) = t.test {
                b.msg_string("", "if");
                strings(b, "", &["eq", key, &value]);
            }
            let run = b.msg_open_array("");
            b.msg_string("", "run_script");
            for arg in t.command {
                b.msg_string("", &arg);
            }
            b.msg_close(run);
            b.msg_close(expression);
            b.msg_u32("", t.delay_ms);
            b.msg_close(item);
            if b.payload().len() >= MAX_MSGLEN {
                return Err(Error::other("too many triggers"));
            }
        }
        b.msg_close(triggers);
        if !self.schemas.is_empty() {
            let validate = b.msg_open_array("validate");
            for schema in self.schemas {
                schema.append(b)?;
            }
            b.msg_close(validate);
        }
        Ok(self.buf)
    }
}

/// Only the query path materializes a reply; no success is inferred from
/// receiving a response body before the bus's final STATUS.
pub fn service_args(name: &str, instance: Option<&str>) -> BlobBuf {
    let mut buf = BlobBuf::new();
    buf.msg_string("name", name);
    if let Some(named) = instance {
        buf.msg_string("instance", named);
    }
    buf
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::UNITS;
    #[test]
    fn boot_path_is_preserved_but_reload_targets_the_unit() -> io::Result<()> {
        let spec = *UNITS.iter().find(|u| u.name == "odhcpd").unwrap();
        let mut reg = Registration::new(spec, "/etc/rc.d/S35odhcpd", true);
        reg.instance("", &["/usr/sbin/odhcpd"], |b| {
            strings(b, "respawn", &["3600", "7", "5"])
        })?;
        reg.reload(&["dhcp"]);
        let expected=owrt_ubus::json::parse(r#"{
            "name":"odhcpd","script":"/etc/rc.d/S35odhcpd",
            "instances":{"instance1":{"trace":true,"command":["/usr/sbin/odhcpd"],"respawn":["3600","7","5"]}},
            "triggers":[["config.change",["if",["eq","package","dhcp"],["run_script","/etc/init.d/odhcpd","reload"]],1000]]
        }"#).unwrap();
        assert_eq!(
            reg.finish()?.payload(),
            convert::object_to_payload(&expected)
        );
        Ok(())
    }
}
