//! Fixed odhcpd lease-file notification. procd owns the service process
//! and the default SIGHUP; never resolve a pid or invoke a shell here.
use crate::wire::{request, service_args};
use owrt_ubus::{BlobBuf, json::Json};
use std::io;

fn notify(call: impl FnOnce(&str, &str, &BlobBuf) -> io::Result<Json>) {
    if let Err(error) = call("service", "signal", &service_args("dnsmasq", None)) {
        // The original shell returns the final json_cleanup status rather
        // than ubus's status. Do not turn a missing dnsmasq into an odhcpd
        // retry loop, but keep the failed notification observable.
        eprintln!("odhcpd-update: {error}");
    }
}

pub fn run() {
    notify(request);
}

#[cfg(test)]
mod tests {
    use super::*;
    use owrt_ubus::{blob::fields, json::parse};

    #[test]
    fn sends_only_the_fixed_service_and_uses_implicit_signal() {
        notify(|object, method, args| {
            assert_eq!((object, method), ("service", "signal"));
            let fields: Vec<_> = fields(args.payload()).collect();
            assert_eq!(fields.len(), 1);
            assert_eq!(fields[0].name, "name");
            assert_eq!(fields[0].as_str(), Some("dnsmasq"));
            Ok(parse("{}").unwrap())
        });
    }
}
