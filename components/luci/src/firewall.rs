//! Firewall status is a read-only projection. The authenticated route
//! selects the operation; cgi-io retains the entry and full command ACLs.
mod labels;
pub mod legacy;
use crate::{
    bus::{Call, string},
    cgi::{Request, Response, Status},
    direct::{Operation, Save, Stack},
    page::{Page, escape},
    session::Session,
};
use owrt_ubus::json::Json;

pub const NFT: &str = "admin/status/nftables";

fn source(bus: &mut impl Call, session: &Session, name: &str) -> Result<Operation, Status> {
    let stack = match name {
        "ruleset" => return Ok(Operation::Ruleset),
        "v4" => Stack::V4,
        "v6" => Stack::V6,
        _ => return Err(Status::Bad),
    };
    // A denied or absent legacy executable selects the ordinary name.
    // It does not authorize either request. Never use a returned path.
    let kind = if session
        .invoke(bus, "file", "stat", [("path", string(stack.legacy_path()))])
        .is_ok()
    {
        Save::Legacy
    } else {
        Save::Standard
    };
    Ok(Operation::Save(stack, kind))
}

pub fn read(bus: &mut impl Call, session: &Session, request: &Request) -> Result<Response, Status> {
    if request.posted("token") != Some(&session.token) {
        return Err(Status::Forbidden);
    }
    source(bus, session, request.posted("source").ok_or(Status::Bad)?)?.stream(session)
}

fn dictionary(page: &Page<'_>) -> String {
    let mut pairs = Vec::with_capacity(labels::IDS.len() + 3);
    for &(key, label, context) in labels::IDS {
        let value = match context {
            "-" => label,
            "" => page.lang.tr(label),
            _ => page.lang.context(label, context),
        };
        pairs.push((key.to_owned(), string(value)));
    }
    for (key, n) in [("flag", 1), ("flags", 2)] {
        pairs.push((
            key.into(),
            string(
                page.lang
                    .plural_context(n, "1 flag", "%d flags", "nft amount of flags"),
            ),
        ));
    }
    pairs.push(("dismiss".into(), string(page.lang.tr("Dismiss"))));
    for (key, english, chinese) in [
        ("visual", "Visual view", "可视化"),
        ("raw", "Rule tables", "原始规则"),
        ("pipeline", "Packet flow", "数据包流向"),
        ("ranking", "Top chains by matched bytes", "链命中流量排行"),
        ("nft.chains", "chains", "条链"),
        ("nft.rules", "rules", "条规则"),
        (
            "nft.empty",
            "No base chains at this hook",
            "此钩子未挂载基础链",
        ),
        ("nft.zero", "No matching counters reported", "暂无命中计数"),
        ("nft.inspect", "Chain rules", "链规则"),
        ("nft.ingress", "Ingress", "入口"),
        ("nft.prerouting", "Prerouting", "路由前"),
        ("nft.input", "Input", "本机接收"),
        ("nft.forward", "Forward", "转发"),
        ("nft.output", "Output", "本机发出"),
        ("nft.postrouting", "Postrouting", "路由后"),
    ] {
        pairs.push((key.into(), string(page.label(english, chinese))));
    }
    escape(&Json::Object(pairs).to_compact())
}

pub fn view(page: &Page<'_>, session: &Session) -> String {
    format!(
        r#"<style>.nft-rules .ifacebadge{{margin:.125em}}.nft-rules.cbi-section-table tr>td{{padding:.25em}}.nft-set,.nft-list{{display:inline-block;vertical-align:middle}}.nft-set-items,.nft-list-items{{display:inline-block;vertical-align:middle;max-width:200px;overflow:hidden;text-overflow:ellipsis}}.ifacebadge.cbi-tooltip-container{{cursor:help}}.ifacebadge.cbi-tooltip-container .cbi-tooltip{{padding:.5em}}</style><div id="view" data-firewall="{}" data-token="{}"><div class="spinning">{}</div></div>"#,
        dictionary(page),
        escape(&session.token),
        page.t("Loading view…")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bus::Rpc;
    struct Probe(bool);
    impl Call for Probe {
        fn call(&mut self, obj: &str, method: &str, params: Json) -> Rpc<Json> {
            assert_eq!((obj, method), ("session", "access"));
            assert_eq!(params.get("object").and_then(Json::as_str), Some("file"));
            assert_eq!(params.get("function").and_then(Json::as_str), Some("stat"));
            self.0 = true;
            Err(6)
        }
    }

    #[test]
    fn plain_save_is_only_a_command_selection_not_an_acl_override() {
        let session = Session {
            id: "a".repeat(32),
            token: "b".repeat(32),
            acl: Json::Null,
        };
        let mut probe = Probe(false);
        for unknown in ["/usr/sbin/nft", "v4 --help", "v6\n", "ruleset&stderr=1"] {
            assert!(matches!(
                source(&mut probe, &session, unknown),
                Err(Status::Bad)
            ));
        }
        assert!(matches!(
            source(&mut probe, &session, "ruleset"),
            Ok(Operation::Ruleset)
        ));
        assert!(!probe.0);
        assert!(matches!(
            source(&mut probe, &session, "v6"),
            Ok(Operation::Save(Stack::V6, Save::Standard))
        ));
        assert!(probe.0);
    }
}
