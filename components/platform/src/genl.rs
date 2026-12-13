//! Raw generic-netlink transport standing in for libnl-tiny as used by
//! iwinfo_nl80211.c: socket setup (`nl80211_init`/`nl80211_close`), message
//! construction (`genlmsg_put` + `NLA_PUT_*`), attribute parsing
//! (`nla_parse`, `nla_parse_nested`, `nla_for_each_nested`) and the
//! `nl80211_send` receive loop with libnl's default callback semantics
//! (sequence check, NLMSG_DONE => finish, NLMSG_ERROR => error/ack).
//!
//! Callers own sockets, sequence ids and deadlines. No shared daemon or policy.
#![forbid(unsafe_code)]

use rustix::io::Errno;
use std::os::fd::OwnedFd;
use std::rc::Rc;
use std::time::Instant;

pub const NLMSG_NOOP: u16 = 0x1;
pub const NLMSG_ERROR: u16 = 0x2;
pub const NLMSG_DONE: u16 = 0x3;
pub const NLMSG_OVERRUN: u16 = 0x4;

pub const NLM_F_REQUEST: u16 = 0x01;
pub const NLM_F_MULTI: u16 = 0x02;
pub const NLM_F_ACK: u16 = 0x04;
pub const NLM_F_DUMP: u16 = 0x300;

pub const NLMSG_HDRLEN: usize = 16;
pub const GENL_HDRLEN: usize = 4;
pub const NLA_HDRLEN: usize = 4;
/// sizeof(struct nlmsgerr) = int error + struct nlmsghdr msg
pub const NLMSGERR_LEN: usize = 4 + NLMSG_HDRLEN;

pub const GENL_ID_CTRL: u16 = 0x10;
pub const CTRL_CMD_GETFAMILY: u8 = 3;
pub const CTRL_ATTR_FAMILY_ID: u16 = 1;
pub const CTRL_ATTR_FAMILY_NAME: u16 = 2;
pub const CTRL_ATTR_MCAST_GROUPS: u16 = 7;
pub const CTRL_ATTR_MCAST_GRP_NAME: u16 = 1;
pub const CTRL_ATTR_MCAST_GRP_ID: u16 = 2;
pub const CTRL_ATTR_MCAST_GRP_MAX: usize = 2;

/// nla_type(): strip NLA_F_NESTED / NLA_F_NET_BYTEORDER.
pub const NLA_TYPE_MASK: u16 = 0x3fff;

/// libnl error codes surfaced by the receive loop (returned negative like
/// `-NLE_*`); iwinfo ignores nl_recvmsgs() return values, so only the sign
/// ever matters.
pub const NLE_RANGE: i32 = 8;
pub const NLE_SEQ_MISMATCH: i32 = 16;
pub const NLE_MSG_OVERFLOW: i32 = 17;
pub const NLE_MSG_TRUNC: i32 = 18;

fn align4(n: usize) -> usize {
    (n + 3) & !3
}

/// struct nl_msg being built: nlmsghdr + genlmsghdr + attributes.
pub struct Msg {
    buf: Vec<u8>,
}

impl Msg {
    /// nlmsg_alloc() + genlmsg_put(req, 0, 0, family, 0, flags, cmd, 0)
    pub fn new(family: u16, cmd: u8, flags: u16) -> Msg {
        let mut buf = Vec::with_capacity(256);
        buf.extend_from_slice(&0u32.to_ne_bytes()); // nlmsg_len, filled on send
        buf.extend_from_slice(&family.to_ne_bytes()); // nlmsg_type
        buf.extend_from_slice(&flags.to_ne_bytes()); // nlmsg_flags
        buf.extend_from_slice(&0u32.to_ne_bytes()); // nlmsg_seq (NL_AUTO_SEQ)
        buf.extend_from_slice(&0u32.to_ne_bytes()); // nlmsg_pid (NL_AUTO_PORT)
        buf.push(cmd); // genlmsghdr.cmd
        buf.push(0); // version
        buf.extend_from_slice(&0u16.to_ne_bytes()); // reserved
        Msg { buf }
    }

    fn put(&mut self, ty: u16, data: &[u8]) {
        let len = (NLA_HDRLEN + data.len()) as u16;
        self.buf.extend_from_slice(&len.to_ne_bytes());
        self.buf.extend_from_slice(&ty.to_ne_bytes());
        self.buf.extend_from_slice(data);
        while !self.buf.len().is_multiple_of(4) {
            self.buf.push(0);
        }
    }

    /// Encoded generic-netlink attributes, without transport headers.
    pub fn attrs(&self) -> AttrIter<'_> {
        AttrIter::new(&self.buf[NLMSG_HDRLEN + GENL_HDRLEN..])
    }

    /// NLA_PUT_U8
    pub fn put_u8(&mut self, ty: u16, value: u8) {
        self.put(ty, &[value]);
    }

    /// NLA_PUT_U32
    pub fn put_u32(&mut self, ty: u16, v: u32) {
        self.put(ty, &v.to_ne_bytes());
    }

    /// NLA_PUT_STRING (NUL-terminated payload)
    pub fn put_string(&mut self, ty: u16, s: &str) {
        let mut d = s.as_bytes().to_vec();
        d.push(0);
        self.put(ty, &d);
    }

    pub fn put_mac(&mut self, ty: u16, mac: &[u8; 6]) {
        self.put(ty, mac);
    }

    /// The caller builds an aligned child NLA list, not untrusted wire bytes.
    pub fn put_nested(&mut self, ty: u16, attrs: &[u8]) -> std::io::Result<()> {
        if attrs.len() > u16::MAX as usize - NLA_HDRLEN || !attrs.len().is_multiple_of(4) {
            return Err(std::io::ErrorKind::InvalidInput.into());
        }
        self.put(ty | 0x8000, attrs);
        Ok(())
    }

    /// NLA_PUT_FLAG
    pub fn put_flag(&mut self, ty: u16) {
        self.put(ty, &[]);
    }

    /// nl_complete_msg(): fill in length, sequence, port and force
    /// NLM_F_REQUEST | NLM_F_ACK (libnl auto-ack mode).
    fn complete(&mut self, seq: u32, pid: u32) {
        let len = self.buf.len() as u32;
        self.buf[0..4].copy_from_slice(&len.to_ne_bytes());
        let flags = u16::from_ne_bytes([self.buf[6], self.buf[7]]) | NLM_F_REQUEST | NLM_F_ACK;
        self.buf[6..8].copy_from_slice(&flags.to_ne_bytes());
        self.buf[8..12].copy_from_slice(&seq.to_ne_bytes());
        self.buf[12..16].copy_from_slice(&pid.to_ne_bytes());
    }
}

/// One received netlink message (header included, `data.len() == nlmsg_len`).
pub struct Nlmsg<'a> {
    pub data: &'a [u8],
}

impl<'a> Nlmsg<'a> {
    fn u16_at(&self, off: usize) -> u16 {
        match self.data.get(off..off + 2) {
            Some(b) => u16::from_ne_bytes([b[0], b[1]]),
            None => 0,
        }
    }

    fn u32_at(&self, off: usize) -> u32 {
        match self.data.get(off..off + 4) {
            Some(b) => u32::from_ne_bytes([b[0], b[1], b[2], b[3]]),
            None => 0,
        }
    }

    pub fn ty(&self) -> u16 {
        self.u16_at(4)
    }

    pub fn flags(&self) -> u16 {
        self.u16_at(6)
    }

    pub fn seq(&self) -> u32 {
        self.u32_at(8)
    }

    /// nlmsg_data()
    pub fn payload(&self) -> &'a [u8] {
        self.data.get(NLMSG_HDRLEN..).unwrap_or(&[])
    }

    /// genlmsghdr->cmd
    pub fn genl_cmd(&self) -> u8 {
        self.payload().first().copied().unwrap_or(0)
    }

    /// genlmsg_attrdata(gnlh, 0) .. genlmsg_attrlen(gnlh, 0)
    pub fn genl_attrs(&self) -> &'a [u8] {
        self.payload().get(GENL_HDRLEN..).unwrap_or(&[])
    }
}

/// struct nlattr view. `raw_type` is the on-wire nla_type field (flags
/// included) because the C code reads `band->nla_type` directly in places.
#[derive(Clone, Copy)]
pub struct Attr<'a> {
    pub raw_type: u16,
    pub data: &'a [u8],
}

impl<'a> Attr<'a> {
    /// nla_type()
    pub fn nla_type(&self) -> u16 {
        self.raw_type & NLA_TYPE_MASK
    }

    /// nla_len()
    pub fn nla_len(&self) -> usize {
        self.data.len()
    }

    // DEVIATION: libnl's nla_get_*() dereference the payload unchecked; an
    // attribute shorter than the requested width reads adjacent memory in C.
    // Here it reads as 0. With policy-validated or kernel-generated
    // attributes the two never differ.
    pub fn get_u8(&self) -> u8 {
        self.data.first().copied().unwrap_or(0)
    }

    pub fn get_u16(&self) -> u16 {
        match self.data.get(0..2) {
            Some(b) => u16::from_ne_bytes([b[0], b[1]]),
            None => 0,
        }
    }

    pub fn get_u32(&self) -> u32 {
        match self.data.get(0..4) {
            Some(b) => u32::from_ne_bytes([b[0], b[1], b[2], b[3]]),
            None => 0,
        }
    }

    pub fn get_u64(&self) -> u64 {
        match self.data.get(0..8) {
            Some(b) => u64::from_ne_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]),
            None => 0,
        }
    }

    /// nla_for_each_nested()
    pub fn nested(&self) -> AttrIter<'a> {
        AttrIter { buf: self.data }
    }
}

/// nla_for_each_attr(): nla_ok() / nla_next() walk.
pub struct AttrIter<'a> {
    buf: &'a [u8],
}

impl<'a> AttrIter<'a> {
    pub fn new(buf: &'a [u8]) -> AttrIter<'a> {
        AttrIter { buf }
    }
}

impl<'a> Iterator for AttrIter<'a> {
    type Item = Attr<'a>;

    fn next(&mut self) -> Option<Attr<'a>> {
        if self.buf.len() < NLA_HDRLEN {
            return None;
        }
        let len = u16::from_ne_bytes([self.buf[0], self.buf[1]]) as usize;
        if len < NLA_HDRLEN || len > self.buf.len() {
            return None;
        }
        let attr = Attr {
            raw_type: u16::from_ne_bytes([self.buf[2], self.buf[3]]),
            data: &self.buf[NLA_HDRLEN..len],
        };
        let step = align4(len).min(self.buf.len());
        self.buf = &self.buf[step..];
        Some(attr)
    }
}

/// `struct nlattr *tb[MAX + 1]`
pub type Tb<'a> = Vec<Option<Attr<'a>>>;

/// struct nla_policy subset: (attribute type, minimum payload length). libnl
/// derives the minimum from the policy type (NLA_U8 => 1, U16 => 2, U32 => 4,
/// U64 => 8, FLAG/NESTED/UNSPEC => 0) unless `.minlen` is given.
pub type Policy = [(u16, u16)];

/// nla_parse(tb, maxtype, head, len, policy): attributes above `maxtype` are
/// skipped, later duplicates override earlier ones, a policy violation stops
/// the walk with -NLE_RANGE (the table filled so far is still returned, as
/// libnl leaves it).
pub fn nla_parse<'a>(payload: &'a [u8], maxtype: usize, policy: &Policy) -> (Tb<'a>, i32) {
    let mut tb: Tb<'a> = vec![None; maxtype + 1];
    for a in AttrIter::new(payload) {
        let t = a.nla_type() as usize;
        if t > maxtype {
            continue;
        }
        if let Some(&(_, minlen)) = policy.iter().find(|p| p.0 as usize == t) {
            if a.nla_len() < minlen as usize {
                return (tb, -NLE_RANGE);
            }
        }
        tb[t] = Some(a);
    }
    (tb, 0)
}

/// nla_parse_nested()
pub fn nla_parse_nested<'a>(attr: Attr<'a>, maxtype: usize, policy: &Policy) -> (Tb<'a>, i32) {
    nla_parse(attr.data, maxtype, policy)
}

/// struct nl80211_state: socket plus resolved family ids.
#[derive(Clone)]
pub struct Nls {
    pub fd: Rc<OwnedFd>,
    pub nl80211: u16,
    pub nlctrl: u16,
    seq: u32,
    deadline: Option<Instant>,
}

/// genl_ctrl_resolve(): CTRL_CMD_GETFAMILY by name -> CTRL_ATTR_FAMILY_ID.
fn genl_ctrl_resolve(st: &mut Nls, name: &str) -> Option<u16> {
    let mut msg = Msg::new(GENL_ID_CTRL, CTRL_CMD_GETFAMILY, 0);
    msg.put_string(CTRL_ATTR_FAMILY_NAME, name);
    let mut id = None;
    let rc = send_on(st, msg, &mut |m: &Nlmsg| {
        for a in AttrIter::new(m.genl_attrs()) {
            if a.nla_type() == CTRL_ATTR_FAMILY_ID {
                id = Some(a.get_u16());
            }
        }
    });
    if rc != 0 {
        return None;
    }
    id
}

/// Connect a private socket. A bounded client applies one deadline to the
/// whole sequence, including the initial family lookup and all dump parts.
pub fn connect(deadline: Option<Instant>) -> Result<Nls, i32> {
    use rustix::net::{self, netlink};
    let fd = net::socket_with(
        net::AddressFamily::NETLINK,
        net::SocketType::RAW,
        net::SocketFlags::CLOEXEC,
        Some(netlink::GENERIC),
    )
    .map_err(|_| -Errno::NOMEM.raw_os_error())?;
    net::bind(&fd, &netlink::SocketAddrNetlink::new(0, 0))
        .map_err(|_| -Errno::NOLINK.raw_os_error())?;
    let mut st = Nls {
        fd: Rc::new(fd),
        nl80211: 0,
        nlctrl: GENL_ID_CTRL,
        seq: 1,
        deadline,
    };
    st.nl80211 = genl_ctrl_resolve(&mut st, "nl80211").ok_or(-Errno::NOENT.raw_os_error())?;
    Ok(st)
}

impl Nls {
    fn budget(&self, mode: rustix::net::sockopt::Timeout) -> Result<(), i32> {
        if let Some(deadline) = self.deadline {
            let time = deadline.saturating_duration_since(Instant::now());
            if time.is_zero() {
                return Err(-Errno::TIMEDOUT.raw_os_error());
            }
            rustix::net::sockopt::set_socket_timeout(&self.fd, mode, Some(time))
                .map_err(|e| -e.raw_os_error())?;
        }
        Ok(())
    }
}
/// One nl_recvmsgs() pass with libnl's default handlers wired the way
/// nl80211_send()/__nl80211_wait() set them up: `err` is the conveyor the
/// error/finish/ack callbacks write to (`*ret = err->error` / `*ret = 0`),
/// `expect_seq` None disables the sequence check (nl80211_wait_seq_check).
/// Returns libnl's nl_recvmsgs() result, which the callers ignore.
pub fn recvmsgs(
    st: &Nls,
    expect_seq: Option<u32>,
    err: &mut i32,
    cb: &mut dyn FnMut(&Nlmsg),
) -> i32 {
    thread_local! {
        // One receive buffer per thread, allocated once: a fresh zeroed 64 KiB
        // vector per recv() cost measurably on the router (two recvs per request).
        static RECV_BUF: std::cell::RefCell<Vec<u8>> = std::cell::RefCell::new(vec![0u8; 65536]);
    }
    RECV_BUF.with(|cell| {
        let mut buf = cell.borrow_mut();
        recvmsgs_into(&mut buf, st, expect_seq, err, cb)
    })
}

fn recvmsgs_into(
    buf: &mut [u8],
    st: &Nls,
    expect_seq: Option<u32>,
    err: &mut i32,
    cb: &mut dyn FnMut(&Nlmsg),
) -> i32 {
    let flags = if st.deadline.is_some() {
        rustix::net::RecvFlags::TRUNC
    } else {
        rustix::net::RecvFlags::empty()
    };
    let (_, n) = match rustix::net::recv(st.fd.as_ref(), &mut *buf, flags) {
        Ok(result) => result,
        Err(error) => return -error.raw_os_error(),
    };
    if n > buf.len() || n == 0 {
        return -NLE_MSG_TRUNC;
    }
    let mut off = 0;
    while off + NLMSG_HDRLEN <= n {
        let len = u32::from_ne_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]]) as usize;
        if len < NLMSG_HDRLEN || off + len > n {
            if st.deadline.is_some() {
                return -NLE_MSG_TRUNC;
            }
            break; // nlmsg_ok() failed
        }
        let msg = Nlmsg {
            data: &buf[off..off + len],
        };
        if let Some(seq) = expect_seq {
            if msg.seq() != seq {
                return -NLE_SEQ_MISMATCH;
            }
        }
        // NLM_F_DUMP_INTR means the dump cannot be used as a consistent snapshot.
        if st.deadline.is_some() && msg.flags() & 0x10 != 0 {
            return -NLE_MSG_OVERFLOW;
        }
        match msg.ty() {
            NLMSG_DONE => {
                // nl80211_msg_finish: *ret = 0, NL_SKIP
                *err = 0;
                if st.deadline.is_some() {
                    if let Some(bytes) = msg.payload().first_chunk::<4>() {
                        *err = i32::from_ne_bytes(*bytes);
                    }
                }
            }
            NLMSG_NOOP => {}
            NLMSG_OVERRUN => return -NLE_MSG_OVERFLOW,
            NLMSG_ERROR => {
                if len < NLMSG_HDRLEN + NLMSGERR_LEN {
                    return -NLE_MSG_TRUNC;
                }
                let e = i32::from_ne_bytes([
                    buf[off + 16],
                    buf[off + 17],
                    buf[off + 18],
                    buf[off + 19],
                ]);
                // nl80211_msg_error: *ret = err->error, NL_STOP
                // nl80211_msg_ack:   *ret = 0,          NL_STOP
                *err = e;
                return 0;
            }
            _ => cb(&msg),
        }
        off += align4(len);
    }
    0
}

/// nl_send_auto_complete() + the `while (err > 0) nl_recvmsgs()` loop of
/// nl80211_send() on an explicit state.
pub fn send_on(st: &mut Nls, mut msg: Msg, cb: &mut dyn FnMut(&Nlmsg)) -> i32 {
    if let Err(e) = st.budget(rustix::net::sockopt::Timeout::Send) {
        return e;
    }
    let seq = st.seq;
    st.seq = st.seq.wrapping_add(1);
    msg.complete(seq, 0);
    let dst = rustix::net::netlink::SocketAddrNetlink::new(0, 0);
    if let Err(error) = rustix::net::sendto(
        st.fd.as_ref(),
        &msg.buf,
        rustix::net::SendFlags::empty(),
        &dst,
    ) {
        return -error.raw_os_error();
    }
    let mut err = 1;
    while err > 0 {
        if let Err(e) = st.budget(rustix::net::sockopt::Timeout::Recv) {
            return e;
        }
        let rc = recvmsgs(st, Some(seq), &mut err, cb);
        if rc != 0 && st.deadline.is_some() {
            return rc;
        }
    }
    err
}

/// Shared nl80211 UAPI ids (Linux nl80211.h, iw 6.17) and conversions.
pub mod wifi {
    use super::Attr;

    /// A borrowed, single-pass view of one (possibly split) band fragment.
    /// No per-band or per-iftype attribute table allocation. Later duplicate
    /// attributes replace earlier values, as in nla_parse(..., NULL).
    #[derive(Default)]
    pub struct BandView<'a> {
        pub ht: Option<u16>,
        pub vht: Option<u32>,
        pub frequencies: Option<Attr<'a>>,
        iftypes: Option<Attr<'a>>,
    }

    #[derive(Default)]
    pub struct IfTypeView<'a> {
        pub he_mac: Option<Attr<'a>>,
        pub he_phy: Option<Attr<'a>>,
        pub eht_phy: Option<Attr<'a>>,
        pub types: Option<Attr<'a>>,
    }

    impl<'a> BandView<'a> {
        pub fn parse(band: Attr<'a>) -> Self {
            let mut view = Self::default();
            for a in band.nested() {
                match a.nla_type() {
                    NL80211_BAND_ATTR_HT_CAPA => view.ht = Some(a.get_u16()),
                    NL80211_BAND_ATTR_VHT_CAPA => view.vht = Some(a.get_u32()),
                    NL80211_BAND_ATTR_FREQS => view.frequencies = Some(a),
                    NL80211_BAND_ATTR_IFTYPE_DATA => view.iftypes = Some(a),
                    _ => {}
                }
            }
            view
        }
        pub fn interfaces(&self) -> impl Iterator<Item = IfTypeView<'a>> {
            self.iftypes
                .into_iter()
                .flat_map(|x| x.nested())
                .map(|value| {
                    let mut view = IfTypeView::default();
                    for a in value.nested() {
                        match a.nla_type() {
                            NL80211_BAND_IFTYPE_ATTR_HE_CAP_MAC => view.he_mac = Some(a),
                            NL80211_BAND_IFTYPE_ATTR_HE_CAP_PHY => view.he_phy = Some(a),
                            NL80211_BAND_IFTYPE_ATTR_EHT_CAP_PHY => view.eht_phy = Some(a),
                            NL80211_BAND_IFTYPE_ATTR_IFTYPES => view.types = Some(a),
                            _ => {}
                        }
                    }
                    view
                })
        }
    }

    pub const NL80211_CMD_GET_INTERFACE: u8 = 5;
    pub const NL80211_CMD_NEW_INTERFACE: u8 = 7;
    pub const NL80211_CMD_DEL_INTERFACE: u8 = 8;
    pub const NL80211_CMD_SET_MESH_CONFIG: u8 = 29;
    pub const NL80211_ATTR_IFINDEX: u16 = 3;
    pub const NL80211_ATTR_IFNAME: u16 = 4;
    pub const NL80211_ATTR_IFTYPE: u16 = 5;
    pub const NL80211_ATTR_MAC: u16 = 6;
    pub const NL80211_ATTR_MESH_CONFIG: u16 = 35;
    pub const NL80211_ATTR_SOFTWARE_IFTYPES: u16 = 121;
    pub const NL80211_ATTR_VIF_RADIO_MASK: u16 = 333;
    pub const NL80211_IFTYPE_ADHOC: u16 = 1;
    pub const NL80211_IFTYPE_AP_VLAN: u16 = 4;
    pub const NL80211_IFTYPE_MONITOR: u16 = 6;
    pub const NL80211_IFTYPE_MESH_POINT: u16 = 7;
    pub const NL80211_CMD_GET_WIPHY: u8 = 1;
    pub const NL80211_CMD_SET_WIPHY: u8 = 2;
    pub const NL80211_CMD_REQ_SET_REG: u8 = 27;
    pub const NL80211_ATTR_WIPHY: u16 = 1;
    pub const NL80211_ATTR_WIPHY_NAME: u16 = 2;
    pub const NL80211_ATTR_SPLIT_WIPHY_DUMP: u16 = 174;
    pub const NL80211_ATTR_WIPHY_BANDS: u16 = 22;
    pub const NL80211_ATTR_CIPHER_SUITES: u16 = 57;
    pub const NL80211_ATTR_EXT_FEATURES: u16 = 217;
    pub const NL80211_ATTR_WIPHY_ANTENNA_AVAIL_TX: u16 = 113;
    pub const NL80211_ATTR_WIPHY_ANTENNA_AVAIL_RX: u16 = 114;
    pub const NL80211_ATTR_WIPHY_RADIOS: u16 = 331;
    pub const NL80211_ATTR_WIPHY_ANTENNA_TX: u16 = 105;
    pub const NL80211_ATTR_WIPHY_ANTENNA_RX: u16 = 106;
    pub const NL80211_ATTR_WIPHY_COVERAGE_CLASS: u16 = 89;
    pub const NL80211_ATTR_WIPHY_TX_POWER_SETTING: u16 = 97;
    pub const NL80211_ATTR_WIPHY_TX_POWER_LEVEL: u16 = 98;
    pub const NL80211_ATTR_WIPHY_FRAG_THRESHOLD: u16 = 63;
    pub const NL80211_ATTR_WIPHY_RTS_THRESHOLD: u16 = 64;
    pub const NL80211_ATTR_REG_ALPHA2: u16 = 33;
    pub const NL80211_BAND_ATTR_FREQS: u16 = 1;
    pub const NL80211_BAND_ATTR_HT_CAPA: u16 = 4;
    pub const NL80211_BAND_ATTR_VHT_CAPA: u16 = 8;
    pub const NL80211_BAND_ATTR_IFTYPE_DATA: u16 = 9;
    pub const NL80211_BAND_IFTYPE_ATTR_IFTYPES: u16 = 1;
    pub const NL80211_BAND_IFTYPE_ATTR_HE_CAP_PHY: u16 = 3;
    pub const NL80211_BAND_IFTYPE_ATTR_HE_CAP_MAC: u16 = 2;
    pub const NL80211_BAND_IFTYPE_ATTR_EHT_CAP_PHY: u16 = 9;
    pub const NL80211_FREQUENCY_ATTR_FREQ: u16 = 1;
    pub const NL80211_FREQUENCY_ATTR_DISABLED: u16 = 2;
    pub const NL80211_WIPHY_RADIO_ATTR_INDEX: u16 = 1;
    pub const NL80211_WIPHY_RADIO_ATTR_FREQ_RANGE: u16 = 2;
    pub const NL80211_WIPHY_RADIO_FREQ_ATTR_START: u16 = 1;
    pub const NL80211_WIPHY_RADIO_FREQ_ATTR_END: u16 = 2;
    pub const NL80211_IFTYPE_AP: u16 = 3;

    /// The release's board detector and libiwinfo intentionally disagree
    /// on the 5 GHz upper boundary, direct PCI children, and sub-GHz values.
    #[derive(Clone, Copy, Eq, PartialEq)]
    pub enum Projection {
        Board,
        Iwinfo,
    }

    impl Projection {
        /// Relative /sys/devices path plus the ordinal on this device.
        /// Callers own discovery: iwinfo queries on demand, while netifd
        /// takes one consistent snapshot for all devices.
        pub fn phy_path(self, relative: &str, ordinal: usize) -> String {
            let path = relative
                .strip_prefix("platform/")
                .filter(|tail| {
                    tail.contains("/pci") || (self == Self::Iwinfo && tail.starts_with("pci"))
                })
                .unwrap_or(relative);
            if ordinal > 0 {
                format!("{path}+{ordinal}")
            } else {
                path.to_owned()
            }
        }

        pub fn channel(self, freq: i32) -> i32 {
            let upper_5ghz = if self == Self::Board { 5950 } else { 5925 };
            if freq < 1000 && self == Self::Board {
                0
            } else if freq == 2484 {
                14
            } else if freq < 2484 {
                freq.saturating_sub(2407) / 5
            } else if (4910..=4980).contains(&freq) {
                (freq - 4000) / 5
            } else if freq == 5935 {
                2
            } else if freq < upper_5ghz {
                (freq - 5000) / 5
            } else if freq <= 45000 {
                /* DMG band lower limit; see 802.11ax D6.1 27.3.22.2 */
                (freq - 5950) / 5
            } else if (58320..=70200).contains(&freq) {
                (freq - 56160) / 2160
            } else {
                0
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_band_view_retains_policy_free_table_semantics_for_every_prefix() {
        let mut raw = Msg::new(1, 1, 0);
        raw.put_u32(4, 123);
        raw.put_u32(4, 456);
        raw.put_u32(8, 789);
        raw.put_flag(1);
        let mut interface = Msg::new(1, 1, 0);
        for id in [1, 2, 3, 9, 3, 33] {
            interface.put_u8(id, id as u8);
        }
        let mut list = Msg::new(1, 1, 0);
        list.put_nested(1, &interface.buf[20..]).unwrap();
        raw.put_nested(9, &list.buf[20..]).unwrap();
        for end in 20..=raw.buf.len() {
            let band = Attr {
                raw_type: 1,
                data: &raw.buf[20..end],
            };
            let view = wifi::BandView::parse(band);
            let (table, _) = nla_parse(band.data, 13, &[]);
            assert_eq!(view.ht, table[4].map(|a| a.get_u16()));
            assert_eq!(view.vht, table[8].map(|a| a.get_u32()));
            assert_eq!(view.frequencies.map(|a| a.data), table[1].map(|a| a.data));
            let original = table[9]
                .into_iter()
                .flat_map(|v| v.nested())
                .collect::<Vec<_>>();
            assert_eq!(view.interfaces().count(), original.len());
            for (record, source) in view.interfaces().zip(original) {
                let (t, _) = nla_parse(source.data, 11, &[]);
                for (id, field) in [
                    (1, record.types),
                    (2, record.he_mac),
                    (3, record.he_phy),
                    (9, record.eht_phy),
                ] {
                    assert_eq!(field.map(|a| a.data), t[id].map(|a| a.data));
                }
            }
        }
        assert!(raw.put_nested(9, &[1; 5]).is_err());
    }

    #[test]
    fn profile_specific_frequency_and_phy_path_edges() {
        use wifi::Projection::*;
        for (freq, board, iwinfo) in [
            (0, 0, -481),
            (2412, 1, 1),
            (2484, 14, 14),
            (4910, 182, 182),
            (5925, 185, -5),
            (5935, 2, 2),
            (5945, 189, -1),
            (5955, 1, 1),
            (58320, 1, 1),
            (70200, 6, 6),
        ] {
            assert_eq!(Board.channel(freq), board);
            assert_eq!(Iwinfo.channel(freq), iwinfo);
        }
        let direct = "platform/pci0000:00";
        assert_eq!(Board.phy_path(direct, 0), direct);
        assert_eq!(Iwinfo.phy_path(direct, 0), "pci0000:00");
        for dialect in [Board, Iwinfo] {
            assert_eq!(dialect.phy_path("platform/soc/pci0", 2), "soc/pci0+2");
            assert_eq!(
                dialect.phy_path("platform/soc/usb0", 0),
                "platform/soc/usb0"
            );
        }
    }

    #[test]
    fn build_and_parse_roundtrip() {
        let mut m = Msg::new(0x1c, 5, NLM_F_DUMP);
        m.put_u32(3, 7);
        m.put_string(4, "wlan0");
        m.put_flag(174);
        m.complete(9, 0);
        let msg = Nlmsg { data: &m.buf };
        assert_eq!(msg.ty(), 0x1c);
        assert_eq!(msg.flags(), NLM_F_DUMP | NLM_F_REQUEST | NLM_F_ACK);
        assert_eq!(msg.seq(), 9);
        assert_eq!(msg.genl_cmd(), 5);
        let (tb, rc) = nla_parse(msg.genl_attrs(), 200, &[(3, 4)]);
        assert_eq!(rc, 0);
        assert_eq!(tb[3].map(|a| a.get_u32()), Some(7));
        assert_eq!(tb[4].map(|a| a.data), Some(&b"wlan0\0"[..]));
        assert!(tb[174].is_some());
        assert_eq!(tb[174].map(|a| a.nla_len()), Some(0));
        // policy violation: 4 bytes required, string attr type 4 has 6, u32 attr shrunk below
        let (_, rc) = nla_parse(msg.genl_attrs(), 200, &[(3, 8)]);
        assert_eq!(rc, -NLE_RANGE);
        // above maxtype is skipped
        let (tb, rc) = nla_parse(msg.genl_attrs(), 100, &[]);
        assert_eq!(rc, 0);
        assert_eq!(tb.len(), 101);
    }
}
