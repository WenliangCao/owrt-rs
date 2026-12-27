use super::{
    App, Array, Download, HtmlInputElement, HtmlSelectElement, JSON, JsCast, JsValue, Object,
    Phase, Result, Value, child, field, model, put, system, transport,
};
use js_sys::futures::spawn_local;
use std::rc::Rc;

struct Built {
    file: Download,
    unsigned: Option<String>,
    name: String,
}

fn image(firmware: &Value, meta: &Value, server: &str, efi: bool) -> Result<Built> {
    let target = field(firmware, "target")?;
    let filesystem = field(firmware, "filesystem")?;
    if field(meta, "target")? != target {
        return Err(JsValue::NULL);
    }
    let images = meta.get("images");
    let record = images
        .items()
        .find(|img| {
            img.get("filesystem").0.as_string().as_deref() == Some(&filesystem)
                && img
                    .get("type")
                    .0
                    .as_string()
                    .is_some_and(|k| model::matches_image(&target, efi, &k))
        })
        .ok_or(JsValue::NULL)?;
    let dir = field(meta, "bin_dir")?;
    let name = field(&record, "name")?;
    let sha = field(&record, "sha256")?;
    if !model::path(&dir) || !model::segment(&name) || !model::checksum(&sha) {
        return Err(JsValue::NULL);
    }
    let url = format!("{server}/store/{dir}/{name}");
    let unsigned = record
        .get("sha256_unsigned")
        .0
        .as_string()
        .filter(|s| model::checksum(s));
    Ok(Built {
        file: Download { url, sha },
        unsigned,
        name,
    })
}

enum Outcome {
    Built(Value),
    Rejected(Value, Option<String>),
}

impl App {
    pub(super) fn package_names(&self) -> Result<Vec<String>> {
        let packages = self.firmware.get("packages").0.dyn_into::<Object>()?;
        let mut names = Object::keys(&packages)
            .iter()
            .filter_map(|v| v.as_string())
            .collect::<Vec<_>>();
        names.sort_unstable();
        Ok(names)
    }

    async fn content(&self, server: &str, choices: &[model::Candidate]) -> Result<String> {
        let version = child(&self.panel, "select")?
            .dyn_into::<HtmlSelectElement>()?
            .value();
        let target = field(&self.firmware, "target")?;
        if !choices.iter().any(|item| item.version == version)
            || !model::segment(&version)
            || !model::path(&target)
        {
            return Err(JsValue::NULL);
        }
        let (profile, mut packages) = if self.advanced() {
            let name = child(&self.panel, "[data-name=profile] input")?
                .dyn_into::<HtmlInputElement>()?
                .value();
            (name, system::packages(&self.panel)?)
        } else {
            (field(&self.firmware, "profile")?, self.package_names()?)
        };
        if profile.is_empty()
            || profile.chars().any(char::is_control)
            || packages
                .iter()
                .any(|item| item.is_empty() || item.chars().any(char::is_control))
        {
            return Err(JsValue::NULL);
        }
        self.busy("building", &self.t("prepare"))?;
        let overview = transport::api(&format!("{server}/api/v1/overview"), None)
            .await?
            .success()?;
        let rev = transport::api(
            &format!("{server}/api/v1/revision/{version}/{target}"),
            None,
        )
        .await?
        .success()?;
        let at = model::revision(&field(&rev, "revision")?).ok_or(JsValue::NULL)?;
        let changes = overview
            .get("branches")
            .get(&model::branch(&version))
            .get("package_changes");
        if !changes.is_list() {
            return Err(JsValue::NULL);
        }
        for item in changes.items() {
            let source = field(&item, "source")?;
            let target = item.get("target");
            let to = target.0.as_string();
            if target.present() && to.is_none() {
                return Err(JsValue::NULL);
            }
            let since = item
                .get("revision")
                .raw()
                .parse::<u64>()
                .map_err(|_| JsValue::NULL)?;
            model::change(&mut packages, &source, to.as_deref(), since, at);
        }
        // Board data belongs only in local diagnostics. A build request
        // contains names, not the installed package versions or a token.
        let data = JSON::parse(&self.firmware.compact())?;
        let names = packages.into_iter().map(JsValue::from).collect::<Array>();
        put(&data, "packages", &names)?;
        put(&data, "profile", &profile.into())?;
        put(&data, "version", &version.into())?;
        JSON::stringify(&data)?.as_string().ok_or(JsValue::NULL)
    }

    async fn poll(
        &self,
        server: &str,
        body: &str,
        mirror: Option<usize>,
        generation: u64,
    ) -> Result<Outcome> {
        let url = format!("{server}/api/v1/build");
        let mut ticket: Option<String> = None;
        loop {
            if self.generation.get() != generation {
                return Err(JsValue::NULL);
            }
            if self.paused.get() {
                transport::interval().await?;
                continue;
            }
            let reply = if let Some(id) = &ticket {
                transport::api(&format!("{url}/{id}"), None).await?
            } else {
                transport::api(&url, Some(body)).await?
            };
            if self.generation.get() != generation {
                return Err(JsValue::NULL);
            }
            let data = reply.json()?;
            match reply.status {
                200 => return Ok(Outcome::Built(data)),
                202 => {
                    let next = field(&data, "request_hash")?;
                    if !model::segment(&next) {
                        return Err(JsValue::NULL);
                    }
                    ticket = Some(next);
                    let position = data.get("queue_position");
                    let status = model::progress(&data.get("imagebuilder_status").raw());
                    if let Some(index) = mirror {
                        let (percent, _) = status.unwrap_or((0, "init"));
                        self.mirror_status(index, &format!("⏳ ({percent}%) {server}"), None)?;
                    } else if position.present() {
                        self.busy(
                            "queued",
                            &self.t("position").replace("%s", &position.text()),
                        )?;
                    } else {
                        let (percent, label) = status.ok_or(JsValue::NULL)?;
                        let info = self
                            .t("progress")
                            .replacen("%s", &percent.to_string(), 1)
                            .replacen("%s", &self.t(label), 1)
                            .replace("%%", "%");
                        self.busy("building", &info)?;
                    }
                    if mirror.is_none() {
                        self.jobs(1)?;
                    }
                    transport::interval().await?;
                }
                _ => return Ok(Outcome::Rejected(data, ticket)),
            }
        }
    }

    async fn mirror(
        &self,
        raw: &str,
        index: usize,
        body: &str,
        unsigned: Option<&str>,
        generation: u64,
    ) -> Result {
        let server = transport::origin(raw)?;
        let Outcome::Built(meta) = self.poll(&server, body, Some(index), generation).await? else {
            return Err(JsValue::NULL);
        };
        let other = image(
            &self.firmware,
            &meta,
            &server,
            self.data.get("efi").truthy(),
        )?;
        if let Some(expected) = unsigned
            && other.unsigned.as_deref() == Some(expected)
        {
            self.mirror_status(index, &format!("✅ {raw}"), None)
        } else {
            self.mirror_status(index, &format!("⚠️ {raw}"), Some(&other.file.url))
        }
    }

    pub(super) async fn build(self: &Rc<Self>, choices: &[model::Candidate]) -> Result {
        let server = self.server()?;
        let generation = self.generation.get();
        let body = Rc::new(self.content(&server, choices).await?);
        match self.poll(&server, &body, None, generation).await? {
            Outcome::Rejected(error, id) => {
                self.jobs(0)?;
                self.diagnostic(&error, id.as_deref())
            }
            Outcome::Built(meta) => {
                let artifact = image(
                    &self.firmware,
                    &meta,
                    &server,
                    self.data.get("efi").truthy(),
                )?;
                let mirrors = self.mirrors()?;
                self.complete(&meta, &artifact.name, &artifact.file, &mirrors)?;
                self.phase.replace(Phase::Ready(artifact.file));
                self.jobs(mirrors.len())?;
                // Bound concurrency independently of the number of configured
                // mirrors. A later dialog never receives stale status updates.
                let workers = mirrors.len().min(3);
                let queue = Rc::new(std::cell::RefCell::new(mirrors.into_iter().enumerate()));
                for _ in 0..workers {
                    let app = self.clone();
                    let unsigned = artifact.unsigned.clone();
                    let payload = body.clone();
                    let queue = queue.clone();
                    spawn_local(async move {
                        loop {
                            let Some((index, raw)) = queue.borrow_mut().next() else {
                                break;
                            };
                            let result = app
                                .mirror(&raw, index, &payload, unsigned.as_deref(), generation)
                                .await;
                            if app.generation.get() != generation {
                                break;
                            }
                            if result.is_err() {
                                let _ = app.mirror_status(index, &format!("🚫 {raw}"), None);
                            }
                            let _ = app.jobs(app.pending.get().saturating_sub(1));
                        }
                    });
                }
                Ok(())
            }
        }
    }
}
