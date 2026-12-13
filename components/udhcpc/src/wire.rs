//! Fixed OpenWrt DHCPv4 framing. No sockets or state transitions.
//! All octets are in network order; no casts or packed structures.
use super::cli::Config;
use std::net::Ipv4Addr;

const COOKIE: [u8; 4] = [99, 130, 83, 99];
const HEADER: usize = 240;
pub(super) const PREFIX: usize = 28;
const MTU: usize = 576;
/// CONFIG_UDHCPC_SLACK_FOR_BUGGY_SERVERS, receive only.
pub(super) const RX_MAX: usize = MTU + 80;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Xid(pub [u8; 4]);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Link {
    pub index: u32,
    pub mac: [u8; 6],
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Address(Ipv4Addr);
impl Address {
    pub fn new(ip: Ipv4Addr) -> Option<Self> {
        (!ip.is_unspecified() && !ip.is_broadcast() && !ip.is_multicast()).then_some(Self(ip))
    }
    pub fn ip(self) -> Ipv4Addr {
        self.0
    }
}

/// An absent or all-zero server ID is the address-less server convention
/// supported by BusyBox; never substitute siaddr, giaddr or the source IP.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Server(pub Ipv4Addr);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Binding {
    pub ip: Address,
    pub server: Server,
}

#[derive(Clone, Copy)]
pub(super) enum Message {
    Discover(Option<Ipv4Addr>),
    Select(Binding),
    Renew(Binding),
    Rebind(Address),
    Release(Binding),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Target {
    Broadcast,
    Unicast(Address, Server),
}

impl Message {
    pub fn target(self) -> Target {
        match self {
            Self::Renew(b) | Self::Release(b) if !b.server.0.is_unspecified() => {
                Target::Unicast(b.ip, b.server)
            }
            _ => Target::Broadcast,
        }
    }
}

/// Validate even the longest form (SELECT, including options 50 and 54)
/// before sending DISCOVER. Never silently omit the client identity later.
pub(super) fn check_size(cfg: &Config) -> Result<(), String> {
    let params = if cfg.parameters.is_empty() {
        0
    } else {
        2 + cfg.parameters.len()
    };
    let total = HEADER
        + 3
        + 12
        + 4
        + params
        + cfg
            .fields
            .iter()
            .map(|(_, data)| data.len() + 2)
            .sum::<usize>()
        + 1;
    if total < MTU - PREFIX {
        Ok(())
    } else {
        Err("options do not fit DHCPREQUEST".into())
    }
}

#[cfg_attr(test, derive(Clone))]
pub(super) struct Frame {
    pub target: Target,
    bytes: [u8; MTU],
    end: usize,
}

impl Frame {
    pub fn new(message: Message, xid: Xid, secs: u16, mac: [u8; 6], cfg: &Config) -> Self {
        let mut frame = Self {
            target: message.target(),
            bytes: [0; MTU],
            end: PREFIX + HEADER,
        };
        let dhcp = &mut frame.bytes[PREFIX..];
        dhcp[..3].copy_from_slice(&[1, 1, 6]);
        dhcp[4..8].copy_from_slice(&xid.0);
        dhcp[8..10].copy_from_slice(&secs.to_be_bytes());
        let client_ip = match message {
            Message::Discover(_) | Message::Select(_) => Ipv4Addr::UNSPECIFIED,
            Message::Renew(b) | Message::Release(b) => b.ip.ip(),
            Message::Rebind(ip) => ip.ip(),
        };
        if cfg.broadcast && client_ip.is_unspecified() {
            dhcp[10] = 0x80;
        }
        dhcp[12..16].copy_from_slice(&client_ip.octets());
        dhcp[28..34].copy_from_slice(&mac);
        dhcp[236..240].copy_from_slice(&COOKIE);
        frame.tlv(
            53,
            &[match message {
                Message::Discover(_) => 1,
                Message::Release(_) => 7,
                _ => 3,
            }],
        );
        match message {
            Message::Discover(Some(hint)) => frame.tlv(50, &hint.octets()),
            Message::Select(b) => {
                frame.tlv(50, &b.ip.ip().octets());
                frame.tlv(54, &b.server.0.octets());
            }
            Message::Release(b) => {
                frame.tlv(54, &b.server.0.octets());
                if let Some((_, id)) = cfg.fields.iter().find(|f| f.0 == 61) {
                    frame.tlv(61, id);
                }
            }
            _ => {}
        }
        if !matches!(message, Message::Release(_)) {
            frame.tlv(57, &(MTU as u16).to_be_bytes());
            if !cfg.parameters.is_empty() {
                frame.tlv(55, &cfg.parameters);
            }
            for (code, data) in &cfg.fields {
                frame.tlv(*code, data);
            }
        }
        frame.bytes[frame.end] = 255;
        // RFC 1542's minimum BOOTP payload, not a 300-byte IP packet.
        frame.end = (frame.end + 1).max(PREFIX + 300);
        if frame.target == Target::Broadcast {
            frame.ipv4(client_ip);
        }
        frame
    }

    fn tlv(&mut self, code: u8, value: &[u8]) {
        let start = self.end;
        self.end += value.len() + 2;
        self.bytes[start] = code;
        self.bytes[start + 1] = value.len() as u8;
        self.bytes[start + 2..self.end].copy_from_slice(value);
    }

    fn ipv4(&mut self, src: Ipv4Addr) {
        let bytes = &mut self.bytes[..self.end];
        bytes[0] = 0x45;
        bytes[2..4].copy_from_slice(&(self.end as u16).to_be_bytes());
        bytes[8..10].copy_from_slice(&[64, 17]);
        bytes[12..16].copy_from_slice(&src.octets());
        bytes[16..20].fill(255);
        bytes[20..24].copy_from_slice(&[0, 68, 0, 67]);
        bytes[24..26].copy_from_slice(&((self.end - 20) as u16).to_be_bytes());
        let udp = udp_checksum(bytes);
        bytes[26..28].copy_from_slice(&(if udp == 0 { 0xffff } else { udp }).to_be_bytes());
        let ip = checksum(&bytes[..20], 0);
        bytes[10..12].copy_from_slice(&ip.to_be_bytes());
    }

    /// The kernel supplies headers for unicast; broadcasts use a packet socket.
    pub fn bytes(&self) -> &[u8] {
        let start = match self.target {
            Target::Broadcast => 0,
            Target::Unicast(..) => PREFIX,
        };
        &self.bytes[start..self.end]
    }
}

fn checksum(bytes: &[u8], mut sum: u32) -> u16 {
    let (pairs, rem) = bytes.as_chunks::<2>();
    for pair in pairs {
        sum += u32::from(u16::from_be_bytes(*pair));
    }
    if let [last] = rem {
        sum += u32::from(*last) << 8;
    }
    while sum > 0xffff {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

fn udp_checksum(data: &[u8]) -> u16 {
    // IPv4 addresses are immediately followed by the UDP header.
    checksum(&data[12..], 17 + (data.len() - 20) as u32)
}

/// Validate Ethernet-free IPv4 datagrams. Ignore trailing link padding.
/// The checksum exception is per-message ancillary metadata from the kernel.
pub(super) fn strip_udp(data: &[u8], checksum_pending: bool) -> Option<&[u8]> {
    if data.len() < PREFIX || data[0] != 0x45 || data[9] != 17 || data[22..24] != [0, 68] {
        return None;
    }
    let n = usize::from(u16::from_be_bytes([data[2], data[3]]));
    if !(PREFIX + HEADER..=RX_MAX).contains(&n) {
        return None;
    }
    let packet = data.get(..n)?;
    if usize::from(u16::from_be_bytes([packet[24], packet[25]])) != n - 20
        || u16::from_be_bytes([packet[6], packet[7]]) & 0x3fff != 0
        || checksum(&packet[..20], 0) != 0
        || (!checksum_pending && packet[26..28] != [0, 0] && udp_checksum(packet) != 0)
    {
        return None;
    }
    Some(&packet[PREFIX..])
}

// Every TLV starts inside one immutable DHCP packet (< 2^16 bytes). Store
// its offset, not a heap-allocated copy or a Vec<Cow> which grows with the
// number of options. Only a genuinely split RFC 3396 value needs storage.
#[derive(Clone, Copy)]
enum Source {
    Absent,
    Inline(u16),
    Joined(u8),
}

struct Fields<'a> {
    packet: &'a [u8],
    source: [Source; 256],
    order: [u8; 256],
    count: u8,
    joined: Vec<Vec<u8>>,
    overload: u8,
}

const _: () = {
    assert!(RX_MAX <= u16::MAX as usize);
    assert!(size_of::<Fields>() <= 1344);
};

impl<'a> Fields<'a> {
    fn parse(packet: &'a [u8]) -> Option<Self> {
        let mut fields = Self {
            packet,
            source: [Source::Absent; 256],
            order: [0; 256],
            count: 0,
            joined: Vec::new(),
            overload: 0,
        };
        fields.scan(HEADER..packet.len())?;
        if fields.overload & 1 != 0 {
            fields.scan(108..236)?;
        }
        if fields.overload & 2 != 0 {
            fields.scan(44..108)?;
        }
        Some(fields)
    }

    fn scan(&mut self, range: std::ops::Range<usize>) -> Option<()> {
        let end = range.end;
        let mut src = &self.packet[range];
        while let Some((&code, tail)) = src.split_first() {
            let at = (end - src.len()) as u16;
            src = tail;
            match code {
                0 => continue,
                255 => return Some(()),
                _ => {}
            }
            let (&len, tail) = src.split_first()?;
            let (part, tail) = tail.split_at_checked(len as usize)?;
            src = tail;
            if part.is_empty() {
                continue;
            }
            if code == 52 {
                self.overload |= part[0] & 3;
                continue;
            }
            let index = code as usize;
            match self.source[index] {
                Source::Absent => {
                    // At most one slot per code; 0, 52 and 255 are reserved.
                    self.source[index] = Source::Inline(at);
                    self.order[self.count as usize] = code;
                    self.count += 1;
                }
                Source::Inline(first) => {
                    let joined = [self.inline(first), part].concat();
                    self.source[index] = Source::Joined(self.joined.len() as u8);
                    self.joined.push(joined);
                }
                Source::Joined(i) => self.joined[i as usize].extend_from_slice(part),
            }
        }
        None // No END in the received portion of this field.
    }

    // Only scan() creates offsets, after checking the whole value with
    // split_at_checked. The original slice stays borrowed for the callback.
    fn inline(&self, offset: u16) -> &'a [u8] {
        let start = usize::from(offset) + 2;
        &self.packet[start..start + usize::from(self.packet[start - 1])]
    }

    fn get(&self, code: u8) -> Option<&[u8]> {
        match self.source[code as usize] {
            Source::Absent => None,
            Source::Inline(offset) => Some(self.inline(offset)),
            Source::Joined(index) => Some(&self.joined[index as usize]),
        }
    }

    fn word(&self, code: u8) -> Option<u32> {
        self.get(code)?.try_into().ok().map(u32::from_be_bytes)
    }
}

#[derive(Clone, Copy)]
pub(super) enum Reply {
    Offer(Binding),
    Ack { ip: Address, lease: Option<u32> },
    Nak,
}

/// Decode once, before advancing a state or opening the callback boundary.
pub(super) struct Packet<'a> {
    pub kind: Reply,
    pub server: Option<Server>,
    pub yiaddr: Ipv4Addr,
    pub siaddr: Ipv4Addr,
    pub gateway: Ipv4Addr,
    pub sname: Option<&'a [u8]>,
    pub file: Option<&'a [u8]>,
    fields: Fields<'a>,
}

impl<'a> Packet<'a> {
    pub fn fields(&self) -> impl Iterator<Item = (u8, &[u8])> {
        let fields = &self.fields;
        fields.order[..fields.count as usize]
            .iter()
            .filter_map(|&code| fields.get(code).map(|value| (code, value)))
    }

    pub fn decode(bytes: &'a [u8], xid: Xid, mac: [u8; 6]) -> Option<Self> {
        if !(HEADER..=RX_MAX - PREFIX).contains(&bytes.len())
            || bytes[..3] != [2, 1, 6]
            || bytes[4..8] != xid.0
            || bytes[28..34] != mac
            || bytes[236..240] != COOKIE
        {
            return None;
        }
        let fields = Fields::parse(bytes)?;
        let ip = |i: usize| Ipv4Addr::new(bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]);
        let yiaddr = ip(16);
        let server = fields.word(54).map(|n| Server(Ipv4Addr::from(n)));
        if fields.get(54).is_some() && server.is_none() {
            return None;
        }
        if server.is_some_and(|s| s.0.is_multicast() || s.0.is_broadcast()) {
            return None;
        }
        let kind = match fields.get(53)? {
            [2] => Reply::Offer(Binding {
                ip: Address::new(yiaddr)?,
                server: server.unwrap_or(Server(Ipv4Addr::UNSPECIFIED)),
            }),
            [5] => {
                let lease = fields.word(51);
                if (fields.get(51).is_some() && lease.is_none()) || lease == Some(0) {
                    return None;
                }
                Reply::Ack {
                    ip: Address::new(yiaddr)?,
                    lease,
                }
            }
            [6] => Reply::Nak,
            _ => return None,
        };
        Some(Self {
            kind,
            server,
            yiaddr,
            siaddr: ip(20),
            gateway: ip(24),
            file: (fields.overload & 1 == 0 && bytes[108] != 0).then_some(&bytes[108..236]),
            sname: (fields.overload & 2 == 0 && bytes[44] != 0).then_some(&bytes[44..108]),
            fields,
        })
    }
}
