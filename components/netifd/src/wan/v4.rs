//! udhcpc: IPv4 address, gateway reachability, option 121/249 routes and 6rd.

use super::{dynamic::Tunnel, integer, put_string, strings, up, Env, Plan, Routes, MAX_BYTES};
use std::net::Ipv4Addr;

struct Lease<'a> {
    text: &'a str,
    address: Ipv4Addr,
    subnet: &'a str,
    network_mask: Option<u32>,
}

impl<'a> Lease<'a> {
    fn parse(env: &'a Env) -> Option<Self> {
        let text = env.get("ip");
        let address = text.parse().ok()?;
        // ipcalc uses mask, not the subnet sent with the address. An absent
        // mask gives no network for either operand; don't invent a host route.
        let network_mask = match env.get("mask") {
            "" => None,
            bits => Some(prefix_mask(bits)?),
        };
        let subnet = match env.get("subnet") {
            "" => "255.255.255.0",
            ip => {
                ip.parse::<Ipv4Addr>().ok()?;
                ip
            }
        };
        Some(Self {
            text,
            address,
            subnet,
            network_mask,
        })
    }

    fn routes(&self, env: &Env, mut rows: Routes<'_>) -> Option<()> {
        // A host route to an off-link router must precede its default route.
        // Each router also gets its own ordered copy of the custom routes.
        let mut custom = Vec::new();
        for route in env.words("CUSTOMROUTES")? {
            custom.push(destination(route)?);
        }
        for gateway in env.words("router")? {
            let router = gateway.parse::<Ipv4Addr>().ok()?;
            if self
                .network_mask
                .is_some_and(|mask| (self.address.to_bits() ^ router.to_bits()) & mask != 0)
            {
                rows.add((gateway, "32"), "", self.text, None)?;
            }
            rows.add(("0.0.0.0", "0"), gateway, self.text, None)?;
            for &dst in &custom {
                rows.add(dst, gateway, self.text, None)?;
            }
        }
        for field in ["staticroutes", "msstaticroutes"] {
            let mut list = env.words(field)?;
            // set_classless_routes has a fresh 128-pair budget per option
            // and ignores a final destination that has no following gateway.
            for _ in 0..128 {
                let (Some(dst), Some(via)) = (list.next(), list.next()) else {
                    break;
                };
                via.parse::<Ipv4Addr>().ok()?;
                rows.add(destination(dst)?, via, self.text, None)?;
            }
        }
        rows.finish();
        Some(())
    }
}

fn prefix_mask(bits: &str) -> Option<u32> {
    let n: u32 = bits.parse().ok()?;
    Some(u32::MAX.checked_shl(32u32.checked_sub(n)?).unwrap_or(0))
}

fn destination(value: &str) -> Option<(&str, &str)> {
    let (dst, bits) = value.split_once('/')?;
    dst.parse::<Ipv4Addr>().ok()?;
    prefix_mask(bits)?;
    Some((dst, bits))
}

pub(super) fn setup<'a>(env: &'a Env, interface: &'a str) -> Option<Plan<'a>> {
    let lease = Lease::parse(env)?;
    let deprecated = env.get("timesrv").is_empty() && !env.get("timesvr").is_empty();
    let mut link = up(|b| {
        for (field, key) in [
            ("ZONE", "zone"),
            ("ntpsrv", "ntpserver"),
            (if deprecated { "timesvr" } else { "timesrv" }, "timeserver"),
            ("hostname", "hostname"),
            ("message", "message"),
        ] {
            put_string(b, key, env.get(field));
        }
        if !env.get("timezone").is_empty() {
            integer(b, "timezone", env.get("timezone").parse().ok()?);
        }
        if !env.get("lease").is_empty() {
            integer(b, "leasetime", env.get("lease").parse::<u32>().ok()?.into());
        }
        put_string(b, "dhcpserver", env.get("serverid"));
        Some(())
    })?;
    let addresses = link.msg_open_array("ipaddr");
    let row = link.msg_open_table("");
    link.msg_string("ipaddr", lease.text)
        .msg_string("mask", lease.subnet);
    link.msg_close(row);
    link.msg_close(addresses);
    lease.routes(env, Routes::new(&mut link, "routes"))?;
    strings(&mut link, "dns", env.words("dns")?);
    strings(&mut link, "dns_search", env.words("domain")?);
    link.msg_string("interface", interface);
    if link.payload().len() > MAX_BYTES {
        return None;
    }
    let tunnel = if env.get("IFACE6RD") != "0" && !env.get("ip6rd").is_empty() {
        Some(Tunnel::six_rd(interface, env)?)
    } else {
        None
    };
    Some(Plan::V4 {
        link,
        deprecated,
        tunnel,
    })
}
