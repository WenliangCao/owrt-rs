use dnsmasq_rs::dns::reply::{filter_rrs, strip_opt};
use std::io::{self, Read, Write};

fn main() -> io::Result<()> {
    let mut data = Vec::new();
    io::stdin().read_to_end(&mut data)?;
    let mut out = io::stdout().lock();
    let mut bytes = data.as_slice();
    while !bytes.is_empty() {
        let mut pair = [0; 2];
        bytes.read_exact(&mut pair)?;
        let kind = u16::from_be_bytes(pair);
        bytes.read_exact(&mut pair)?;
        let size = usize::from(u16::from_be_bytes(pair));
        let mut packet = vec![0; size];
        bytes.read_exact(&mut packet)?;
        let result = if kind == 0 {
            strip_opt(&mut packet)
        } else {
            filter_rrs(&mut packet, &[kind])
        }
        .unwrap();
        assert_eq!(
            result.removed,
            if size == packet.len() {
                0
            } else {
                result.matched
            }
        );
        out.write_all(&u16::try_from(result.matched).unwrap().to_be_bytes())?;
        out.write_all(&u16::try_from(packet.len()).unwrap().to_be_bytes())?;
        out.write_all(&packet)?;
    }
    out.flush()
}
