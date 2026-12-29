//! Keep the LuCI Bootstrap controls and local translations. The large
//! indexes flow from cgi-exec to the browser, never through this template.
use super::*;
use crate::html::escape;
use std::fmt::Write as _;

// Page-specific Bootstrap rules from luci-app-package-manager (Apache-2.0).
const STYLE: &str = r#"<style type="text/css">
.controls{display:flex;margin:.5em 0 1em;flex-wrap:wrap;justify-content:space-around}
.controls>*{padding:.25em;white-space:nowrap;flex:1 1 33%;box-sizing:border-box;display:flex;flex-wrap:wrap}
.controls>:first-child,.controls>*>label{flex-basis:100%;min-width:250px}
.controls>:nth-child(2),.controls>:nth-child(3){flex-basis:20%}
.controls>*>.btn{flex-basis:20px;text-align:center}
.controls>*>*{flex-grow:1;align-self:center}
.controls>div>input{width:auto}
.td.version,.td.size,ul.deps li>span{white-space:nowrap}
ul.deps,ul.deps ul,ul.errors{margin-left:1em}
ul.deps li,ul.errors li{list-style:none}
ul.deps li:before{content:"↳";display:inline-block;width:1em;margin-left:-1em}
ul.errors li{color:#c44;font-size:90%;font-weight:bold;padding-left:1.5em}
ul.errors li:before{content:"⚠";display:inline-block;width:1.5em;margin-left:-1.5em}
</style>"#;
fn labels(page: &Page) -> String {
    let fields=[
("display","Displaying %d-%d of %d"),
("noPackages","No packages"),
("none","No information available"),
("noMatch","No packages matching \"<strong>%h</strong>\"."),
("reset","Reset"),
("loading","Loading package information…"),
("disk","%s used (%1024mB used of %1024mB, %1024mB free)"),
("install","Install…"),
("remove","Remove…"),
("upgrade","Upgrade…"),
("present","Installed"),
("missing","Not available"),
("requires","Requires update to %h %h"),
("needs","Needs upgrade"),
("incompatible","Version incompatible"),
("constraint","Require version %h %h,\ninstalled %h"),
("absent","Not installed"),
("unmet","Required dependency package <em>%h</em> is not available in any repository."),
("badLocal","The installed version of package <em>%h</em> is not compatible, require %s while %s is installed."),
("badFeed","The repository version of package <em>%h</em> is not compatible, require %s but only %s is available."),
("unpacked","~%1024mB installed"),
("compressed","~%1024mB compressed"),
("unknown","unknown"),
("total","Require approx. %1024mB size for %d package(s) to install."),
("additional","Suggested translations require approx. %1024mB additional space."),
("depends","Dependencies"),
("description","Description"),
("detail","Details for package <em>%h</em>"),
("version","Version"),
("size","Size"),
("suggestions","Suggested translations"),
("bundle","Install suggested translation packages as well"),
("overwrite","Allow overwriting conflicting package files"),
("cancel","Cancel"),
("add","Install"),
("manual","Manually install package"),
("warning","Installing packages from untrusted sources is a potential security risk! Really attempt to install <em>%h</em>?"),
("notFound","The package <em>%h</em> is not available in any configured repository."),
("attempt","Really attempt to install <em>%h</em>?"),
("configuration","%s Configuration"),
("retrieve","Loading configuration data…"),
("opkgConfig","Below is a listing of the various configuration files used by <em>opkg</em>. Use <em>opkg.conf</em> for global settings and <em>customfeeds.conf</em> for custom repository entries. The configuration in the other files may be changed but is usually not preserved by <em>sysupgrade</em>."),
("apkConfig","Below is a listing of the various configuration files used by <em>apk</em>. The configuration in the other files may be changed but is usually not preserved by <em>sysupgrade</em>."),
("save","Save"),
("saving","Saving configuration data…"),
("removing","Remove package <em>%h</em>"),
("auto","Automatically remove unused dependencies"),
("del","Remove"),
("executing","Executing package manager"),
("waiting","Waiting for the <em>%s %h</em> command to complete…"),
("errors","Errors"),
("failed","The <em>%s %h</em> command failed with code <code>%d</code>."),
("dismiss","Dismiss"),
("error","Request failed"),
("uploading","Uploading file…"),
("select","Please select the file to upload."),
("browse","Browse…"),
("upload","Upload"),
("name","Name"),
("md5","MD5"),
("sha256","SHA256"),
    ].into_iter().map(|(k,v)|(k.to_owned(),string(page.lang.tr(v)))).collect();
    escape(&Json::Object(fields).to_compact())
}

pub fn view(p: &Page, s: &Session, writable: bool) -> String {
    let manager = Manager::current();
    let m = manager.name();
    let ext = if manager == Manager::Apk {
        ".apk"
    } else {
        ".ipk"
    };
    let off = if writable { "" } else { " disabled" };
    let warning=p.t("<strong>Warning!</strong> Package operations can <a %s>break your system</a>.")
        .replace("&lt;strong&gt;","<strong>").replace("&lt;/strong&gt;","</strong>")
        .replace("&lt;a %s&gt;",r#"<a href="https://openwrt.org/meta/infobox/upgrade_packages_warning" target="_blank" rel="noreferrer">"#)
        .replace("&lt;/a&gt;","</a>");
    let mut out = format!(
        r#"<div id="view" data-software="{m}" class="record-list" data-token="{}" data-labels="{}">{STYLE}<h2>{}</h2><div class="cbi-map-descr"><span>{}</span><br><span>{warning}</span></div>"#,
        escape(&s.token),
        labels(p),
        p.t("Software"),
        p.t("Install additional software and upgrade existing packages with %s.")
            .replace("%s", m)
    );
    let _ = write!(
        out,
        r#"<div class="cbi-section"><div class="controls"><div><label id="disk-space-label">{}:</label><div class="cbi-progressbar" title="{}"><div>&nbsp;</div></div></div>"#,
        p.t("Disk space"),
        p.t("unknown")
    );
    let _ = write!(
        out,
        r#"<div><label id="filter-label">{}:</label><span class="control-group"><input type="text" aria-labelledby="filter-label" name="filter" placeholder="{}"><button class="btn cbi-button" data-ui="clear">{}</button></span></div>"#,
        p.t("Filter"),
        p.t("Type to filter…"),
        p.t("Clear")
    );
    let _ = write!(
        out,
        r#"<div><label id="download-label">{}:</label><span class="control-group"><input type="text" aria-labelledby="download-label" name="install" placeholder="{}"{off}><button class="btn cbi-button cbi-button-action" data-ui="manual"{off}>{}</button></span></div>"#,
        p.t("Download and install package"),
        p.t("Package name or URL…"),
        p.t("OK")
    );
    let _ = write!(
        out,
        r#"<div><label id="action-label">{}:</label> <span class="control-group"><button class="btn cbi-button-positive" data-command="update" data-ui="update"{off}>{}</button> <button class="btn cbi-button-action" data-ui="upload"{off}>{}</button> <button class="btn cbi-button-neutral" data-ui="config">{}</button></span></div>"#,
        p.t("Actions"),
        p.t("Update lists…"),
        p.t("Upload Package…"),
        p.t("Configure %s").replace("%s", m)
    );
    let _ = write!(
        out,
        r#"<div><label>{}:</label> <div>"#,
        p.t("Display LuCI translation packages")
    );
    for (key, label, tip) in [
        (
            "lang",
            "filtered",
            "Display base translation packages and translation packages for already installed languages only",
        ),
        ("all", "all", "Display all available translation packages"),
        ("none", "none", "Hide all translation packages"),
    ] {
        if key != "lang" {
            out.push_str(" &nbsp; ");
        }
        // Keep the space and label in distinct text runs. Joining them
        // changes the measured width of the original inline radio group.
        let selected = if key == "lang" { " checked" } else { "" };
        let _ = write!(
            out,
            r#"<label data-tooltip="{}"><input type="radio" name="filter_i18n" value="{key}"{selected}> <!---->{}</label>"#,
            p.t(tip),
            escape(p.lang.context(label, "Display translation packages"))
        );
    }
    out.push_str(r#"</div></div></div></div><ul class="cbi-tabmenu mode">"#);
    for (tab, label, css) in [
        ("available", "Available", "available cbi-tab"),
        ("installed", "Installed", "installed cbi-tab-disabled"),
        ("updates", "Updates", "installed cbi-tab-disabled"),
    ] {
        let _ = write!(
            out,
            r##"<li data-mode="{tab}" class="{css}"><a href="#">{}</a></li>"##,
            p.t(label)
        );
    }
    let pager = format!(
        r#"<div class="controls" style="display:none"><div class="pager center"><button class="btn cbi-button-neutral prev" data-ui="prev" aria-label="{}">«</button><div class="text"></div><button class="btn cbi-button-neutral next" data-ui="next" aria-label="{}">»</button></div></div>"#,
        p.t("Previous page"),
        p.t("Next page")
    );
    let _ = write!(
        out,
        r#"</ul><div class="cbi-section">{pager}<table id="packages" class="table"><thead><tr class="tr cbi-section-table-titles table-titles">"#
    );
    for (css, title) in [
        ("col-2 left", p.t("Package name")),
        ("col-2 left version", p.t("Version")),
        ("col-1 center size", p.t("Size (%s)").replace("%s", ext)),
        ("col-10 left", p.t("Description")),
    ] {
        let _ = write!(
            out,
            r#"<th class="th {css}" data-sortable-row="true">{title}</th>"#
        );
    }
    let _ = write!(
        out,
        r#"<th class="th right cbi-section-actions">&nbsp;</th></tr></thead><tbody></tbody></table>{pager}</div></div>"#
    );
    out
}
