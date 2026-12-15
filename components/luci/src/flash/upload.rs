//! Backup and image inspection have distinct policy; the upload and
//! ownership proof are shared with package staging.
use super::{
    Call, Json, Layout, Output, Page, Response, Session, Status, UPGRADE, exec, failure, json,
    object, render, result, string,
};
pub(super) use crate::staging::Receipt;
use crate::staging::Slot;
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Artifact {
    Backup,
    Image,
}
pub(super) enum Options {
    Restore,
    Flash {
        keep: bool,
        force: bool,
        skip: bool,
        pkgs: bool,
    },
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Gate {
    Allowed,
    Force,
    Blocked,
}
pub(super) struct Verdict {
    pub valid: bool,
    pub fits: bool,
    pub keep: bool,
    pub skip: bool,
    pub gate: Gate,
    pub test: Output,
}
impl Verdict {
    fn from_reply(data: &Json, test: Output, layout: &Layout, size: u64) -> Result<Self, Status> {
        let flag = |name| match data.get(name) {
            Some(Json::Bool(v)) => Ok(*v),
            _ => Err(Status::Unavailable),
        };
        let valid = flag("valid")?;
        let keep = flag("allow_backup")?;
        let fits = layout.bytes == 0 || size <= layout.bytes;
        let gate = if valid && fits && test.code == 0 {
            Gate::Allowed
        } else if flag("forceable")? {
            Gate::Force
        } else {
            Gate::Blocked
        };
        Ok(Self {
            valid,
            fits,
            keep,
            skip: layout.reset,
            gate,
            test,
        })
    }
    fn inspect(bus: &mut impl Call, s: &Session, size: u64) -> Result<Self, Status> {
        let layout = Layout::read(bus, s)?;
        if !layout.platform {
            return Err(Status::Bad);
        }
        let path = Artifact::Image.path();
        let data = s
            .invoke(
                bus,
                "system",
                "validate_firmware_image",
                [("path", string(path))],
            )
            .map_err(Status::Ubus)?;
        let test = exec(bus, s, UPGRADE, &["--test", path])?;
        Self::from_reply(&data, test, &layout, size)
    }
    fn args(
        &self,
        keep: bool,
        force: bool,
        skip: bool,
        pkgs: bool,
    ) -> Result<Vec<&'static str>, Status> {
        if self.gate == Gate::Blocked
            || force != (self.gate == Gate::Force)
            || (keep && !self.keep)
            || (!keep && (skip || pkgs))
            || (skip && !self.skip)
        {
            return Err(Status::Bad);
        }
        Ok([
            (!keep, "-n"),
            (force, "--force"),
            (skip, "-u"),
            (pkgs, "-k"),
            (true, Artifact::Image.path()),
        ]
        .into_iter()
        .filter_map(|(on, arg)| on.then_some(arg))
        .collect())
    }
}

impl Artifact {
    pub fn name(self) -> &'static str {
        match self {
            Self::Backup => "backup",
            Self::Image => "image",
        }
    }

    fn slot(self) -> Slot {
        match self {
            Self::Backup => Slot::Backup,
            Self::Image => Slot::Image,
        }
    }
    fn path(self) -> &'static str {
        self.slot().path()
    }
    pub fn receive(
        self,
        page: &Page,
        bus: &mut impl Call,
        s: &Session,
        len: usize,
        expected: Option<[u8; 64]>,
    ) -> Result<Response, Status> {
        self.slot().authorize(bus, s)?;
        if self == Self::Image && !Layout::read(bus, s)?.platform {
            return Err(Status::Bad);
        }

        self.slot()
            .receive(bus, s, len, expected, |bus, receipt, id| {
                self.inspect(page, bus, s, receipt, id)
            })
    }
    fn inspect(
        self,
        page: &Page,
        bus: &mut impl Call,
        s: &Session,
        receipt: &Receipt,
        id: &str,
    ) -> Result<Response, Status> {
        let html = match self {
            Self::Backup => {
                let list = exec(bus, s, "/bin/tar", &["-tzf", self.path()])?;
                if list.code != 0 || list.stdout.trim().is_empty() {
                    self.slot().remove(bus, s, id)?;
                    return Ok(failure(
                        page,
                        "The uploaded backup archive is not readable",
                        &list,
                    ));
                }
                render::restore(page, &list.stdout)
            }
            Self::Image => render::image(
                page,
                receipt,
                &Verdict::inspect(bus, s, receipt.len as u64)?,
            ),
        };

        let key = self.slot().issue(bus, s, receipt, id)?;
        Ok(json(object([
            ("state", string(self.name())),
            ("ticket", string(key)),
            ("html", string(html)),
        ])))
    }

    pub fn finish(
        self,
        page: &Page,
        bus: &mut impl Call,
        s: &Session,
        key: &str,
        options: Option<Options>,
    ) -> Result<Response, Status> {
        let claim = self.slot().claim(bus, s, key, false)?;
        let len = claim.receipt.len;
        let args = match (self, &options) {
            (_, None) => Vec::new(),
            (Self::Backup, Some(Options::Restore)) => {
                if !s.has(bus, "file", "/sbin/reboot", "exec") {
                    return Err(Status::Forbidden);
                }
                vec!["--restore-backup", self.path()]
            }
            (
                Self::Image,
                Some(Options::Flash {
                    keep,
                    force,
                    skip,
                    pkgs,
                }),
            ) => Verdict::inspect(bus, s, len as u64)?.args(*keep, *force, *skip, *pkgs)?,
            _ => return Err(Status::Bad),
        };

        claim.consume(bus, s)?;
        if options.is_none() {
            claim.remove(bus, s)?;
            return Ok(result("cancel"));
        }
        let v = exec(bus, s, UPGRADE, &args)?;
        match self {
            Self::Backup => {
                if v.code != 0 {
                    return Ok(failure(page, "The restore command failed with code %d", &v));
                }
                let reboot = exec(bus, s, "/sbin/reboot", &[])?;
                if reboot.code != 0 {
                    return Ok(failure(
                        page,
                        "The reboot command failed with code %d",
                        &reboot,
                    ));
                }
                Ok(result("restore"))
            }
            Self::Image => {
                if v.code != 0 {
                    return Ok(failure(
                        page,
                        "The sysupgrade command failed with code %d",
                        &v,
                    ));
                }
                Ok(result("flash"))
            }
        }
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
