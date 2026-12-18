//! A UCI delta never treats omission as deletion. Deletes for all
//! sections precede additions, which precede changes.
use crate::{
    bus::{Call, string},
    cgi::Status,
    session::Session,
};
use owrt_ubus::json::Json;
#[derive(Default)]
pub(super) struct Delta {
    pub remove: Vec<Json>,
    pub set: Vec<(String, Json)>,
}
impl Delta {
    pub fn change(&mut self, key: &str, old: Option<&Json>, value: Option<Json>) {
        if value.as_ref() == old {
            return;
        }
        match value {
            Some(v) => self.set.push((key.to_owned(), v)),
            None => self.remove.push(string(key)),
        }
    }
}

pub(super) struct Target<'a> {
    config: &'static str,
    section: &'a str,
    pub delta: Delta,
}
impl<'a> Target<'a> {
    pub fn new(config: &'static str, section: &'a str) -> Self {
        Self {
            config,
            section,
            delta: Delta::default(),
        }
    }
    pub fn delete_options(&mut self, bus: &mut impl Call, s: &Session) -> Result<(), Status> {
        if self.delta.remove.is_empty() {
            return Ok(());
        }
        s.invoke(
            bus,
            "uci",
            "delete",
            [
                ("config", string(self.config)),
                ("section", string(self.section)),
                (
                    "options",
                    Json::Array(std::mem::take(&mut self.delta.remove)),
                ),
            ],
        )
        .map_err(Status::Ubus)?;
        Ok(())
    }
    pub fn update(self, bus: &mut impl Call, s: &Session) -> Result<(), Status> {
        if self.delta.set.is_empty() {
            return Ok(());
        }
        s.invoke(
            bus,
            "uci",
            "set",
            [
                ("config", string(self.config)),
                ("section", string(self.section)),
                ("values", Json::Object(self.delta.set)),
            ],
        )
        .map_err(Status::Ubus)?;
        Ok(())
    }
}
