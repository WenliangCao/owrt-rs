//! Native LuCI CGI. Each request gets fresh menu, transport and session
//! state. The browser has no privileged channel and cannot grant itself
//! an ACL by selecting a route.

#![forbid(unsafe_code)]

mod amount;
mod apply;
mod assets;
mod bus;
mod cgi;
mod changes;
mod channel;
mod config;
mod diagnostic_default;
mod diagnostics;
mod direct;
mod firewall;
mod flash;
mod gateway;
mod graph;
mod html;
mod i18n;
mod identity;
mod key;
mod keyfile;
mod logs;
mod menu;
mod overview;
mod packages;
mod page;
mod peer;
mod plural;
mod processes;
mod reboot;
mod repokeys;
mod routes;
mod services;
mod session;
mod software;
mod sshkeys;
mod staging;
mod system;
mod theme_default;

use bus::{Bus, Call, object};
use cgi::{Request, Response, Status};
use config::Settings;
use i18n::Catalog;
use menu::Node;
use owrt_ubus::json::Json;
use page::Page;
use session::Session;
use std::io::{self, Write};
use std::process::ExitCode;

fn page_for<'a>(
    path: &'a str,
    lang: &'a Catalog,
    settings: &Settings,
    board: &'a Json,
) -> Page<'a> {
    Page {
        requested_path: path,
        lang,
        theme: settings.theme(),
        host: board.get("hostname").and_then(Json::as_str).unwrap_or("?"),
        recovery: board.get("rootfs_type").and_then(Json::as_str) == Some("initramfs"),
    }
}

fn dispatch(req: &Request) -> Result<Response, Status> {
    let settings = Settings::read();
    let mut bus = Bus::connect().map_err(|_| Status::Unavailable)?;
    let session = Session::restore(&mut bus, req);
    let menu = Node::read(session.as_ref().map(|s| &s.acl)).map_err(|_| Status::Unavailable)?;
    let Some(route) = menu.resolve(&req.path, session.is_some()) else {
        if session.is_none() || req.method != "GET" {
            return Err(Status::NotFound);
        }
        let catalog = Catalog::read(settings.language(&req.accept_language));
        let board = bus
            .call("system", "board", object([]))
            .unwrap_or(Json::Null);
        let page = page_for(&req.path, &catalog, &settings, &board);
        return Ok(Response::empty(Status::NotFound).body(page.not_found(&menu)));
    };
    if route.cors && req.method == "OPTIONS" {
        return Ok(Response::empty(Status::Ok)
            .header(
                "access-control-allow-origin",
                req.origin.as_deref().unwrap_or("*"),
            )
            .header("access-control-allow-methods", "GET, POST, OPTIONS"));
    }

    match route.path.as_str() {
        "admin/menu" => return Ok(Response::json(menu.json().to_bytes())),
        "admin/ubus" => return Ok(gateway::handle(&mut bus, &req.body, session.as_ref())),
        "admin/translations" => {
            let lang = req
                .path
                .strip_prefix("admin/translations/")
                .filter(|s| config::valid_language(s))
                .map_or_else(|| settings.language(&req.accept_language), str::to_owned);
            let mut response = Response::empty(Status::Ok).body(Catalog::read(lang).translations());
            response.mime = "application/javascript; charset=UTF-8";
            return Ok(response);
        }
        "admin/uci/confirm"
        | "admin/uci/apply_rollback"
        | "admin/uci/apply_unchecked"
        | "admin/uci/revert" => {
            if !route.allowed {
                return Err(Status::Forbidden);
            }
            let action = route.path.trim_start_matches("admin/uci/");
            return Ok(apply::handle(
                &mut bus,
                action,
                req,
                session.as_ref(),
                settings.rollback(),
            ));
        }
        _ => {}
    }

    let catalog = Catalog::read(settings.language(&req.accept_language));
    let board = bus
        .call("system", "board", object([]))
        .unwrap_or(Json::Null);
    let path = if route.aliased {
        &route.path
    } else {
        &req.path
    };
    let page = page_for(path, &catalog, &settings, &board);

    let Some(session) = session else {
        let mut invalid = false;
        if let Some((user, pass)) = req.credentials() {
            invalid = !user.is_empty();
            if let Ok(new) = Session::login(&mut bus, user, pass, settings.timeout()) {
                return Ok(new.redirect(req));
            }
        }
        return Ok(Response::empty(Status::Forbidden)
            .header("x-luci-login-required", "yes")
            .body(page.login(route.node.title(), invalid)));
    };
    if !route.allowed {
        return Err(Status::Forbidden);
    }
    if route.path == "admin/status/overview" && req.method == "GET" {
        match req.value("dashboard") {
            Some("live") => {
                return Ok(Response::json(
                    overview::dashboard::live(&mut bus, &session).to_bytes(),
                ));
            }
            Some("links") => {
                return Ok(Response::json(
                    overview::dashboard::links(&mut bus, &session, &menu).to_bytes(),
                ));
            }
            _ => {}
        }
        if req.value("poll") != Some("1") && req.value("view") != Some("overview") {
            let content = overview::dashboard::render(&page, &mut bus, &session, &board, &menu);
            let changes = changes::Review::read(&page, &mut bus, &session, &settings);
            return Ok(Response::empty(Status::Ok)
                .body(page.frame(&menu, &route, &content, &changes, true)));
        }
    }
    if route.path == system::interfaces::PATH && req.method == "POST" && req.value("peer").is_some()
    {
        if req.submission(&session.token, "peer")? != "1" {
            return Err(Status::Bad);
        }
        return direct::Operation::Peer.stream(&session);
    }
    if matches!(
        route.path.as_str(),
        system::ipset::PATH | system::wireless::PATH
    ) && req.method == "POST"
        && (req.upload.is_some() || req.value("file").is_some())
    {
        return system::file_action(req, &mut bus, &session, route.writable, &route.path);
    }
    if matches!(
        route.path.as_str(),
        system::interfaces::PATH | system::wireless::PATH
    ) {
        use system::{Delivery, Outcome, interfaces, wireless};
        let wifi = route.path == wireless::PATH;
        let writes = route.writable;
        let delivery = match req.method.as_str() {
            "GET" if req.value("live") == Some("1") => {
                return if wifi {
                    wireless::poll(&page, &mut bus, &session, writes)
                } else {
                    let mode = if req.value("modal") == Some("0") {
                        interfaces::Projection::Table
                    } else {
                        interfaces::Projection::WithEditor
                    };
                    interfaces::poll(&page, &mut bus, &session, writes, mode)
                };
            }
            "GET" => Delivery::Document,
            "POST" if req.posted("inspect").is_some() => {
                return if wifi {
                    wireless::inspect(&page, req, &mut bus, &session, writes)
                } else {
                    interfaces::inspect(&page, req, &mut bus, &session, writes)
                };
            }
            "POST" => match if wifi {
                wireless::submit(&page, req, &mut bus, &session, writes)
            } else {
                interfaces::submit(&page, req, &mut bus, &session, writes)
            }? {
                Outcome::Link => return Ok(Response::empty(Status::Ok)),
                Outcome::Journal => Delivery::Readback,
            },
            _ => return Err(Status::Method),
        };
        let mut counts = std::collections::BTreeMap::new();
        let review =
            changes::Review::checked_with(&page, &mut bus, &session, &settings, |package, id| {
                if matches!(
                    (wifi, package),
                    (true, "wireless") | (false, "network" | "dhcp")
                ) {
                    *counts.entry(id.to_owned()).or_default() += 1
                }
            });
        let response = Response::empty(Status::Ok);
        let changes = match review {
            Some(changes) => changes,
            None if delivery == Delivery::Readback => return Err(Status::Unavailable),
            None => Default::default(),
        };
        let content = if wifi {
            wireless::view(&page, &mut bus, &session, writes, &counts)
        } else {
            interfaces::view(&page, &mut bus, &session, writes, &counts, delivery)
        }?;
        return Ok(response.body(if delivery == Delivery::Readback {
            changes.indicator + &changes.dialog + &content
        } else {
            page.frame(&menu, &route, &content, &changes, false)
        }));
    }
    if matches!(
        route.path.as_str(),
        firewall::legacy::STANDALONE | firewall::legacy::COMPANION
    ) && req.method == "POST"
    {
        return firewall::legacy::submit(&mut bus, &session, req, route.writable);
    }
    if route.path == firewall::NFT && req.method == "POST" {
        return firewall::read(&mut bus, &session, req);
    }
    if route.path == system::attended::PATH && req.method != "GET" {
        return Err(Status::Method);
    }
    let firewall_settings = system::fw::Screen::route(&route.path);
    if (firewall_settings.is_some()
        || matches!(
            route.path.as_str(),
            system::routing::PATH
                | system::ipset::PATH
                | system::switch::PATH
                | system::dns::PATH
                | system::dhcp::PATH
        ))
        && !matches!(req.method.as_str(), "GET" | "POST")
    {
        return Err(Status::Method);
    }
    if route.path == diagnostics::PATH {
        match req.method.as_str() {
            "POST" => return diagnostics::submit(req, &session),
            "GET" => {}
            _ => return Err(Status::Method),
        }
    }
    if route.path == software::PATH {
        match req.method.as_str() {
            "POST" => return software::submit(req, &mut bus, &session, route.writable),
            "GET" => {}
            _ => return Err(Status::Method),
        }
    }
    if route.path == flash::PATH {
        match req.method.as_str() {
            "POST" => return flash::submit(&page, req, &mut bus, &session, route.writable),
            "GET" => {}
            _ => return Err(Status::Method),
        }
    }
    if route.path == reboot::PATH {
        if req.method == "POST" {
            return reboot::submit(req, &mut bus, &session, route.writable);
        }
        if req.method != "GET" {
            return Err(Status::Method);
        }
        // A single read drives both the header indicator and the warning.
        // Do not present a failed journal read as a clean state.
        let changes = changes::Review::checked(&page, &mut bus, &session, &settings)
            .ok_or(Status::Unavailable)?;
        let view = reboot::view(
            &page,
            &session,
            &settings,
            route.writable,
            !changes.indicator.is_empty(),
        );
        return Ok(
            Response::empty(Status::Ok).body(page.frame(&menu, &route, &view, &changes, false))
        );
    }
    if route.path == repokeys::PATH && req.method == "POST" {
        return repokeys::submit(req, &mut bus, &session, route.writable);
    }
    if route.path == sshkeys::PATH && req.method == "POST" {
        return sshkeys::submit(&page, req, &mut bus, &session, route.writable);
    }
    if route.path == identity::PATH && req.method == "POST" {
        return identity::submit(req, &mut bus, &session, route.writable);
    }
    let editor = services::Editor::route(&route.path);
    if let Some(editor) = editor {
        match req.method.as_str() {
            "POST" => return editor.submit(req, &mut bus, &session, route.writable),
            "GET" => {}
            _ => return Err(Status::Method),
        }
    }
    let log = logs::Log::route(&route.path);
    if let Some(log) = log
        && req.method == "POST"
    {
        return log.read(&mut bus, &session, req);
    }
    if route.path == "admin/status/processes" && req.method == "POST" {
        processes::signal(&mut bus, &session, req, route.writable)?;
        return Ok(Response::json(
            processes::snapshot(&mut bus, &session)?.to_bytes(),
        ));
    }
    if route.path == "admin/status/overview" && req.method == "POST" {
        req.action(&session.token, 1)?;
        if req.posted("radio").is_some() {
            if let system::Outcome::Link = system::wireless::overview::act(&mut bus, &session, req)?
            {
                return Ok(Response::empty(Status::Ok));
            }
        } else if let Some(choice) = req.posted("upgrades") {
            overview::upgrades::update(&mut bus, &session, choice, route.writable)?;
        } else {
            overview::reserve(&mut bus, &session, req, route.writable)?;
        }
        // Render the actual journal, not guessed edits. A transport failure
        // here must never cause a second add to be attempted.
        let changes = changes::Review::read(&page, &mut bus, &session, &settings);
        if changes.indicator.is_empty() {
            return Err(Status::Unavailable);
        }
        return Ok(Response::empty(Status::Ok).body(changes.indicator + &changes.dialog));
    }
    let sections = system::sections::Editor::route(&route.path);
    if req.method == "POST"
        && (matches!(
            route.path.as_str(),
            system::PATH
                | system::leds::PATH
                | system::mounts::PATH
                | system::dns::PATH
                | system::dhcp::PATH
                | system::routing::PATH
                | system::switch::PATH
                | system::ipset::PATH
        ) || sections.is_some()
            || firewall_settings.is_some())
    {
        let mut migrations = None;
        let response = if route.path == system::mounts::PATH {
            match system::mounts::submit(req, &mut bus, &session, route.writable)? {
                system::mounts::Outcome::Journal => Response::empty(Status::Ok),
                system::mounts::Outcome::Immediate(reply) => return Ok(reply),
            }
        } else if let Some(screen) = firewall_settings {
            screen.submit(req, &mut bus, &session, route.writable)?
        } else if route.path == system::dhcp::PATH {
            system::dhcp::submit(req, &mut bus, &session, route.writable)?
        } else if route.path == system::dns::PATH {
            system::dns::submit(req, &mut bus, &session, route.writable)?
        } else if route.path == system::ipset::PATH {
            system::ipset::submit(req, &mut bus, &session, route.writable)?
        } else if route.path == system::switch::PATH {
            migrations = Some(system::switch::submit(
                &page,
                req,
                &mut bus,
                &session,
                route.writable,
            )?);
            Response::empty(Status::Ok)
        } else if route.path == system::routing::PATH {
            system::routing::submit(req, &mut bus, &session, route.writable)?
        } else if route.path == system::leds::PATH {
            system::leds::submit(req, &mut bus, &session, route.writable)?
        } else if let Some(sections) = sections {
            sections.submit(req, &mut bus, &session, route.writable)?
        } else {
            let response = system::submit(req, &mut bus, &session, route.writable)?;
            if req.posted("action") != Some("save") {
                return Ok(response);
            }
            response
        };
        let changes = changes::Review::checked(&page, &mut bus, &session, &settings)
            .ok_or(Status::Unavailable)?;
        let mut content = changes.indicator + &changes.dialog;
        // A zone edit changes a graph and may create a network. A VLAN
        // change can rename several interface bindings in the same form.
        // Return the authoritative session projection in the same round trip;
        // no client-side replay or second request with an assumed delta.
        if !content.is_empty()
            && matches!(firewall_settings, Some(system::fw::Screen::Zones))
            && req.posted("migrate").is_none()
        {
            let view = system::fw::Screen::Zones.view(&page, &mut bus, &session, route.writable)?;
            content.push_str(&view);
        } else if let Some(notices) = migrations {
            let view = system::switch::view(&page, &mut bus, &session, route.writable, &notices)?;
            content.push_str(&view);
        }
        return Ok(response.body(content));
    }
    if route.path == system::dhcp::PATH && req.value("leases") == Some("1") {
        return system::dhcp::leases(&mut bus, &session);
    }
    if route.path == system::switch::PATH && req.value("ports") == Some("1") {
        return system::switch::links(&page, &mut bus, &session);
    }
    if route.path == system::PATH && req.value("clock") == Some("1") {
        return system::time(&mut bus, &session);
    }
    if route.path == "admin/logout" {
        return session
            .logout(&mut bus, req)
            .map_err(|_| Status::Unavailable);
    }
    let content = if let Some(screen) = firewall_settings {
        screen.view(&page, &mut bus, &session, route.writable)?
    } else if let Some(sections) = sections {
        sections.view(&page, &mut bus, &session, route.writable)?
    } else {
        match route.path.as_str() {
            system::attended::PATH => {
                system::attended::view(&page, &mut bus, &session, route.writable)?
            }
            diagnostics::PATH => diagnostics::view(&page, &mut bus, &session)?,
            software::PATH => software::view(&page, &session, route.writable),
            flash::PATH => flash::view(&page, &mut bus, &session, route.writable)?,
            repokeys::PATH => repokeys::view(&page, &mut bus, &session, route.writable)?,
            sshkeys::PATH => sshkeys::view(&page, &mut bus, &session, route.writable)?,
            identity::PATH => identity::view(&page, &session, route.writable),
            system::mounts::PATH => {
                system::mounts::view(&page, &mut bus, &session, route.writable)?
            }
            system::dhcp::PATH => system::dhcp::view(&page, &mut bus, &session, route.writable)?,
            system::dns::PATH => system::dns::view(&page, &mut bus, &session, route.writable)?,
            system::ipset::PATH => system::ipset::view(&page, &mut bus, &session, route.writable)?,
            system::switch::PATH => {
                system::switch::view(&page, &mut bus, &session, route.writable, &[])?
            }
            system::routing::PATH => {
                system::routing::view(&page, &mut bus, &session, route.writable)?
            }
            system::leds::PATH => system::leds::view(&page, &mut bus, &session, route.writable)?,
            system::PATH => system::view(&page, &mut bus, &session, route.writable)?,
            channel::PATH => channel::view(&page, &mut bus, &session),
            firewall::legacy::STANDALONE | firewall::legacy::COMPANION => {
                firewall::legacy::view(&page, &mut bus, &session)
            }
            firewall::NFT => firewall::view(&page, &session),
            graph::LOAD | graph::BANDWIDTH | graph::WIRELESS | graph::CONNECTIONS => {
                graph::render(&page, &route.path, &mut bus, &session)
            }
            "admin/status/routes" => routes::view(&page, &mut bus, &session, routes::Format::Text),
            "admin/status/routesj" => routes::view(&page, &mut bus, &session, routes::Format::Json),
            "admin/status/processes" => processes::view(&page, &mut bus, &session)?,
            "admin/status/overview" => {
                let version = overview::fetch(&mut bus, &session, "luci", "getVersion");
                let skip = if req.method == "GET" && req.value("poll") == Some("1") {
                    req.value("skip")
                } else {
                    None
                };
                overview::render(
                    &page,
                    &mut bus,
                    &session,
                    &board,
                    &version,
                    route.writable,
                    skip,
                )
            }
            _ => match (editor, log) {
                (Some(editor), _) => editor.view(&page, &mut bus, &session, route.writable)?,
                (_, Some(log)) => log.view(&page, &mut bus, &session),
                _ => return Err(Status::Unsupported),
            },
        }
    };
    if req.method == "GET" && req.value("poll") == Some("1") {
        return Ok(Response::empty(Status::Ok).body(content));
    }
    let mut content = content;
    if route.path == "admin/status/overview" {
        overview::upgrades::append(
            &mut content,
            &page,
            &mut bus,
            &session,
            &board,
            route.writable,
        );
    }
    let changes = changes::Review::read(&page, &mut bus, &session, &settings);
    Ok(Response::empty(Status::Ok).body(page.frame(&menu, &route, &content, &changes, false)))
}

fn main() -> io::Result<ExitCode> {
    let mut args = std::env::args_os();
    let name = args.next().unwrap_or_default();
    if name == direct::WRAPPER {
        logs::run_wrapper()?;
        return Ok(ExitCode::SUCCESS);
    }
    if name == peer::ENTRY {
        return peer::run(args);
    }
    if name == packages::ENTRY {
        return packages::run(args);
    }
    if name == diagnostic_default::ENTRY {
        diagnostic_default::run()?;
        return Ok(ExitCode::SUCCESS);
    }
    if name == theme_default::ENTRY {
        theme_default::run()?;
        return Ok(ExitCode::SUCCESS);
    }
    let reply = Request::read()
        .and_then(|req| dispatch(&req))
        .unwrap_or_else(Response::empty);
    let mut output = io::BufWriter::new(io::stdout().lock());
    reply.send(&mut output)?;
    output.flush()?;
    Ok(ExitCode::SUCCESS)
}
