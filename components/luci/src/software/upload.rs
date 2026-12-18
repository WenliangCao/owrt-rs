use super::*;
use crate::bus::object;

pub(super) fn receive(
    bus: &mut impl Call,
    s: &Session,
    m: Manager,
    len: usize,
) -> Result<Response, Status> {
    let slot = m.upload();
    slot.receive(bus, s, len, None, |bus, data, id| {
        let key = slot.issue(bus, s, data, id)?;
        Ok(Response::json(
            object([
                ("ticket", string(key)),
                ("md5", string(&data.md5)),
                ("sha256", string(&data.sha)),
            ])
            .to_bytes(),
        ))
    })
}

pub(super) fn finish(
    bus: &mut impl Call,
    s: &Session,
    m: Manager,
    key: &str,
    install: bool,
) -> Result<Response, Status> {
    let slot = m.upload();
    let claim = slot.claim(bus, s, key, !install)?;
    if !install {
        claim.consume(bus, s)?;
        claim.remove(bus, s)?;
        return Ok(Response::json(b"true".to_vec()));
    }
    let mut cmd = Invocation::new("install");
    cmd.add(&format!("--luci-upload={}", claim.receipt.sha))?;
    cmd.add(slot.path())?;
    // Keep a cancellation capability only, so dismissal may clean up the
    // exact file without exposing the pathname as an RPC input.
    claim.cleanup_only(bus, s, key)?;
    drop(claim);
    direct::package(s, cmd)
}
