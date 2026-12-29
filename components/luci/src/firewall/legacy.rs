//! Both routes expose the same iptables view. Existence of an IPv6
//! binary chooses a second tab, never a new permission.
use crate::{
    bus::{Call, string},
    cgi::{Request, Response, Status},
    direct::{Operation, Stack, Table},
    page::{Page, escape},
    session::Session,
};
use owrt_ubus::json::Json;

pub const STANDALONE: &str = "admin/status/iptables";
pub const COMPANION: &str = "admin/status/nftables/iptables";

enum Action {
    Inspect(Stack, Table),
    Zero(Stack),
    Restart,
}

impl Action {
    fn parse(source: &str) -> Option<Self> {
        let (family, table) = match source {
            "restart" => return Some(Self::Restart),
            "reset-v4" => return Some(Self::Zero(Stack::V4)),
            "reset-v6" => return Some(Self::Zero(Stack::V6)),
            _ => source.split_once('-')?,
        };
        let family = match family {
            "v4" => Stack::V4,
            "v6" => Stack::V6,
            _ => return None,
        };
        let table = match table {
            "filter" => Table::Filter,
            "nat" => Table::Nat,
            "mangle" => Table::Mangle,
            "raw" => Table::Raw,
            _ => return None,
        };
        Some(Self::Inspect(family, table))
    }

    fn run(
        self,
        bus: &mut impl Call,
        session: &Session,
        writable: bool,
    ) -> Result<Response, Status> {
        match self {
            Self::Inspect(stack, table) => Operation::List(stack, table).stream(session),
            _ if !writable => Err(Status::Forbidden),
            Self::Restart => Operation::Restart.stream(session),
            Self::Zero(stack) => {
                // Reset goes through file.exec, restart through cgi-io.
                // They do not have interchangeable authorization rules.
                let result = session
                    .invoke(
                        bus,
                        "file",
                        "exec",
                        [
                            ("command", string(stack.program())),
                            ("params", Json::Array(vec![string("-Z")])),
                        ],
                    )
                    .map_err(Status::Ubus)?;
                if !crate::bus::command_succeeded(&result) {
                    return Err(Status::Unavailable);
                }
                Ok(Response::empty(Status::Ok))
            }
        }
    }
}

pub fn submit(
    bus: &mut impl Call,
    session: &Session,
    req: &Request,
    writable: bool,
) -> Result<Response, Status> {
    if req.posted("token") != Some(&session.token) {
        return Err(Status::Forbidden);
    }
    req.posted("source")
        .and_then(Action::parse)
        .ok_or(Status::Bad)?
        .run(bus, session, writable)
}

const LABELS: &[(&str, &str)] = &[
    ("table", "Table"),
    ("chain", "Chain"),
    ("policy", "Policy"),
    ("packets", "Packets"),
    ("traffic", "Traffic"),
    ("references", "References"),
    ("packets-short", "Pkts."),
    ("target", "Target"),
    ("protocol", "Prot."),
    ("in", "In"),
    ("out", "Out"),
    ("source", "Source"),
    ("destination", "Destination"),
    ("options", "Options"),
    ("comment", "Comment"),
    ("empty", "No rules in this chain."),
    ("rule", "Rule"),
    ("hide", "Hide empty chains"),
    ("show", "Show empty chains"),
    ("raw", "Show raw counters"),
    ("human", "Human-readable counters"),
    ("restart", "Unable to restart firewall: %s"),
    ("reset-v4", "Unable to reset iptables counters: %s"),
    ("reset-v6", "Unable to reset ip6tables counters: %s"),
    ("dismiss", "Dismiss"),
    ("denied", "Permission denied"),
    ("missing", "Resource not found"),
    ("unknown", "Unknown error code"),
];

pub fn view(page: &Page<'_>, bus: &mut impl Call, session: &Session) -> String {
    let missing = matches!(
        session.invoke(bus, "file", "stat", [("path", string(Stack::V4.program()))]),
        Err(owrt_ubus::status::NOT_FOUND)
    );
    let dual = session
        .invoke(bus, "file", "stat", [("path", string(Stack::V6.program()))])
        .is_ok();
    let labels = Json::Object(
        LABELS
            .iter()
            .map(|&(id, text)| (id.to_owned(), string(page.lang.tr(text))))
            .chain([(
                "unavailable".into(),
                string(page.label(
                    "Unable to read legacy firewall rules.",
                    "未能读取旧版防火墙规则。",
                )),
            )])
            .collect(),
    );
    let mut body = format!(
        r#"<div id="view" data-legacy="{}" data-token="{}" class="record-list"><h2>{}</h2><div class="action-bar">"#,
        escape(&labels.to_compact()),
        escape(&session.token),
        page.t("Firewall Status"),
    );
    if missing && !dual {
        body.push_str(r#"<fieldset disabled style="display:contents">"#);
    }
    body.push_str(&format!(
            r#"<button class="cbi-button" data-hide-empty="false">{}</button> <button class="cbi-button" data-raw-counters="false">{}</button> <button class="cbi-button" data-action="reset">{}</button> "#,
            page.t("Hide empty chains"), page.t("Show raw counters"), page.t("Reset Counters")
        ));
    if missing && !dual {
        body.push_str("</fieldset>");
    }
    body.push_str(&format!(
        r#"<button class="cbi-button" data-action="restart">{}</button></div>"#,
        page.t("Restart Firewall")
    ));
    let spinner = format!(
        r#"<p><em class="spinning">{}</em></p>"#,
        page.t("Collecting data...")
    );
    let ipv4 = if missing {
        format!(
            r#"<p class="cbi-section" role="status" data-missing-iptables>{}</p>"#,
            page.label(
                "iptables is not installed. IPv4 legacy rules are unavailable.",
                "未安装 iptables，无法读取旧版 IPv4 防火墙规则。"
            )
        )
    } else {
        spinner.clone()
    };
    if dual {
        let v4 = page.t("IPv4 Firewall");
        let v6 = page.t("IPv6 Firewall");
        body.push_str(&format!(r##"<ul class="cbi-tabmenu"><li class="cbi-tab" data-tab="iptables"><a href="#">{v4}</a></li><li class="cbi-tab-disabled" data-tab="ip6tables"><a href="#">{v6}</a></li></ul><div data-initialized="true"><div data-tab="iptables" data-tab-title="{v4}" data-tab-active="true">{ipv4}</div><div data-tab="ip6tables" data-tab-title="{v6}">{spinner}</div></div>"##));
    } else {
        body.push_str(&format!(
            r#"<div><div data-tab="iptables" data-tab-active="true">{ipv4}</div></div>"#
        ));
    }
    body.push_str("</div>");
    body
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bus::Rpc;
    struct NoCall;
    impl Call for NoCall {
        fn call(&mut self, _: &str, _: &str, _: Json) -> Rpc<Json> {
            panic!("read-only action reached the bus")
        }
    }
    #[test]
    fn exactly_eight_read_shapes_and_three_separately_authorized_writes() {
        for family in ["v4", "v6"] {
            for table in ["filter", "nat", "mangle", "raw"] {
                assert!(matches!(
                    Action::parse(&format!("{family}-{table}")),
                    Some(Action::Inspect(..))
                ));
            }
        }
        for bad in [
            "v4-filter -Z",
            "v6-raw\n",
            "v4-nat-more",
            "v5-raw",
            "reset",
            "restart ",
            "ruleset",
        ] {
            assert!(Action::parse(bad).is_none());
        }
        let session = Session {
            id: "a".repeat(32),
            token: "b".repeat(32),
            acl: Json::Null,
        };
        for name in ["restart", "reset-v4", "reset-v6"] {
            assert!(matches!(
                Action::parse(name)
                    .unwrap()
                    .run(&mut NoCall, &session, false),
                Err(Status::Forbidden)
            ));
        }
    }
}
