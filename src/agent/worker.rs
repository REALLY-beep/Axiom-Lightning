//! One background STA per named session. The user's normal WebViews and
//! browser IPC are deliberately unavailable in this process.
use super::*;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::mpsc,
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tao::{
    dpi::{LogicalPosition, LogicalSize},
    event_loop::EventLoop,
    window::{Window, WindowBuilder},
};
use webview2_com::{
    CallDevToolsProtocolMethodCompletedHandler, Microsoft::Web::WebView2::Win32::*,
    PermissionRequestedEventHandler, WebResourceRequestedEventHandler, take_pwstr,
};
use windows::Win32::{System::Com::CoCreateGuid, UI::WindowsAndMessaging::*};
use windows_core::{HSTRING, Interface, PWSTR, w};
use wry::{PageLoadEvent, WebContext, WebView, WebViewExtWindows};

fn pump() {
    // SAFETY: dispatch only this thread's messages, including WebView2 callbacks.
    unsafe {
        let mut msg = MSG::default();
        for _ in 0..128 {
            if !PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                break;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

fn poll<T>(timeout: Duration, mut check: impl FnMut() -> Result<Option<T>>) -> Result<T> {
    let start = Instant::now();
    loop {
        pump();
        if let Some(value) = check()? {
            return Ok(value);
        }
        ensure!(start.elapsed() < timeout, "Timed out waiting for WebView2");
        thread::sleep(Duration::from_millis(10));
    }
}

// Only fixed, internal protocol methods are used. No debugging port is opened.
fn cdp(view: &WebView, method: &str, args: Value) -> Result<Value> {
    let (tx, rx) = mpsc::channel();
    let done = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |status, raw| {
        let _ = tx.send(status.is_ok().then_some(raw));
        Ok(())
    }));
    // SAFETY: WebView2 owns the callback until completion on the STA.
    unsafe {
        view.webview().CallDevToolsProtocolMethod(
            &HSTRING::from(method),
            &HSTRING::from(args.to_string()),
            &done,
        )?;
    }
    let raw = poll(Duration::from_secs(6), || Ok(rx.try_recv().ok()))?
        .with_context(|| format!("WebView2 failed: {method}"))?;
    Ok(serde_json::from_str(&raw)?)
}

fn restrict(view: &WebView, scope: Policy) -> Result<()> {
    crate::security::install(view)?;
    let core = view.webview();
    let deny = PermissionRequestedEventHandler::create(Box::new(|_, args| {
        if let Some(args) = args {
            unsafe {
                args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)?;
            }
        }
        Ok(())
    }));
    let filter = WebResourceRequestedEventHandler::create(Box::new(move |core, args| {
        if let (Some(core), Some(args)) = (core, args) {
            let mut raw = PWSTR::null();
            // SAFETY: arguments and sender remain alive for this callback.
            unsafe {
                args.Request()?.Uri(&mut raw)?;
                let url = take_pwstr(raw);
                if !url.starts_with("data:") && !url.starts_with("blob:") && !scope.allows(&url) {
                    let env = core.cast::<ICoreWebView2_2>()?.Environment()?;
                    args.SetResponse(&env.CreateWebResourceResponse(
                        None,
                        403,
                        w!("Forbidden"),
                        w!(""),
                    )?)?;
                }
            }
        }
        Ok(())
    }));
    let mut token = 0;
    // SAFETY: all handlers are registered before navigating the child view.
    unsafe {
        core.Settings()?.SetAreDefaultScriptDialogsEnabled(false)?;
        core.add_PermissionRequested(&deny, &mut token)?;
        core.add_WebResourceRequested(&filter, &mut token)?;
        core.cast::<ICoreWebView2_22>()?
            .AddWebResourceRequestedFilterWithRequestSourceKinds(
                w!("*"),
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
                COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
            )?;
    }
    Ok(())
}

fn confirm(session: &str, origin: &str, action: &str, label: &str) -> bool {
    let label: String = label
        .chars()
        .filter(|c| !c.is_control() && !matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
        .take(256)
        .collect();
    let message = HSTRING::from(format!(
        "Сеанс {session}\nСайт {origin}\n\nРазрешить {action}?\n{label}"
    ));
    // SAFETY: no window handles shared, No is the default.
    unsafe {
        MessageBoxW(
            None,
            &message,
            w!("Lightning · Управление агентом"),
            MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2 | MB_SETFOREGROUND,
        ) == IDYES
    }
}

fn agent_plugin_info(raw: &str) -> Result<Value> {
    let info = crate::plugins::validate_manifest(raw).map_err(anyhow::Error::msg)?;
    ensure!(
        info["permissions"]
            .as_array()
            .is_some_and(|p| p.iter().all(|v| v == "page.css")),
        "Only page.css plugins are supported in agent sessions"
    );
    Ok(info)
}

fn confirm_plugin(session: &str, action: &str, info: &Value) -> Result<()> {
    let mut details = format!(
        "{} · {}\nAPI {}\nРазрешения {}\nSHA-256 {}\n",
        info["id"].as_str().unwrap_or(""),
        info["version"].as_str().unwrap_or(""),
        info["api_version"].as_str().unwrap_or(""),
        info["permissions"],
        info["sha256"].as_str().unwrap_or("")
    );
    if let Some(scopes) = info["scopes"].as_array() {
        for scope in scopes {
            details.push_str(&format!(
                "\nДомены {} · пути {}",
                scope["domains"], scope["paths"]
            ));
        }
    }
    ensure!(
        details.len() <= 6000,
        "Plugin scope too large for confirmation"
    );
    let message = HSTRING::from(format!(
        "Сеанс {session} · изолированный профиль\n\nРазрешить {action}?\nДомены включают поддомены. Пустые пути означают весь сайт.\n\n{details}"
    ));
    // SAFETY: the message remains alive during the synchronous dialog.
    let answer = unsafe {
        MessageBoxW(
            None,
            &message,
            w!("Lightning · Управление плагинами"),
            MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2 | MB_SETFOREGROUND,
        )
    };
    ensure!(answer == IDYES, "User denied action");
    Ok(())
}

fn truncate_json(value: &mut Value, max: usize) {
    if let Some(text) = value.as_str()
        && text.chars().count() > max
    {
        *value = json!(text.chars().take(max).collect::<String>());
    }
}

// page.js already bounds every field. Re-apply the same limits here so a
// malformed renderer reply can never exceed the documented DOM result shape.
fn bound_dom(result: &mut Value, limit: usize) -> Result<()> {
    let object = result.as_object_mut().context("Invalid DOM result")?;
    let mut matches = match object.get_mut("matches").map(Value::take) {
        Some(Value::Array(matches)) => matches,
        _ => anyhow::bail!("Invalid DOM result"),
    };
    matches.truncate(limit);
    let count = object
        .get("count")
        .and_then(Value::as_u64)
        .unwrap_or(matches.len() as u64)
        .min(5000);
    let truncated = object
        .get("truncated")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        || count > matches.len() as u64;
    for item in matches.iter_mut() {
        let Some(item) = item.as_object_mut() else {
            continue;
        };
        for (key, max) in [
            ("tag", 64),
            ("id", 128),
            ("text", 160),
            ("display", 32),
            ("visibility", 32),
            ("opacity", 16),
        ] {
            if let Some(value) = item.get_mut(key) {
                truncate_json(value, max);
            }
        }
        if let Some(classes) = item.get_mut("classes").and_then(Value::as_array_mut) {
            classes.truncate(16);
            for class in classes {
                truncate_json(class, 64);
            }
        }
        if let Some(attrs) = item.get_mut("attrs").and_then(Value::as_object_mut) {
            attrs.retain(|key, _| {
                matches!(
                    key.as_str(),
                    "href"
                        | "title"
                        | "aria-label"
                        | "role"
                        | "type"
                        | "name"
                        | "alt"
                        | "placeholder"
                )
            });
            for (key, value) in attrs.iter_mut() {
                truncate_json(value, if key == "href" { 512 } else { 256 });
            }
        }
    }
    object.insert("matches".into(), Value::Array(matches));
    object.insert("count".into(), json!(count));
    object.insert("truncated".into(), json!(truncated));
    Ok(())
}

struct Tab {
    access: Policy,
    id: u64,
    css: Option<crate::plugins::page_css::Subscription>,
    view: WebView,
    title: Rc<RefCell<String>>,
    loaded: Rc<Cell<bool>>,
    world: Rc<Cell<Option<i64>>>,
}
impl Tab {
    fn origin(&self) -> Result<String> {
        let url = self.view.url()?;
        ensure!(self.access.allows(&url), "Page outside allowed origins");
        Ok(url::Url::parse(&url)?.origin().ascii_serialization())
    }

    fn eval(&self, args: &Value) -> Result<Value> {
        let context = if let Some(id) = self.world.get() {
            id
        } else {
            let tree = cdp(&self.view, "Page.getFrameTree", json!({}))?;
            let frame = tree["frameTree"]["frame"]["id"]
                .as_str()
                .context("No main frame")?;
            let world = cdp(
                &self.view,
                "Page.createIsolatedWorld",
                json!({"frameId":frame,"worldName":"LightningAutomation"}),
            )?;
            let id = world["executionContextId"]
                .as_i64()
                .context("Missing isolated world")?;
            self.world.set(Some(id));
            id
        };
        let expression = format!("{}({args})", include_str!("page.js"));
        let mut response = cdp(
            &self.view,
            "Runtime.evaluate",
            json!({
                "contextId":context,"expression":expression,"returnByValue":true,"timeout":2000
            }),
        )?;
        let result = response["result"]["value"].take();
        if let Some(err) = result["error"].as_str() {
            anyhow::bail!("{err}");
        }
        ensure!(result.is_object(), "Document unavailable. Inspect again");
        Ok(result)
    }
}

struct Host<'a> {
    token: String,
    preview: Option<u64>,
    root: &'a Path,
    dir: &'a Path,
    name: &'a str,
    scope: Policy,
    approved: Vec<String>,
    tabs: Vec<Tab>,
    active: Option<u64>,
    next_id: u64,
    next_ref: u64,
    downloads: Rc<RefCell<Vec<Value>>>,
    context: WebContext,
    plugins: crate::plugins::Registry,
    window: Window,
}
impl Host<'_> {
    fn panel(&mut self, r: &Value) -> Result<Value> {
        self.check()?;
        if r["panel"] == "list" {
            let tabs: Vec<_> = self
                .tabs
                .iter()
                .map(|tab| {
                    let host = tab
                        .view
                        .url()
                        .ok()
                        .and_then(|s| url::Url::parse(&s).ok())
                        .and_then(|u| u.host_str().map(str::to_string));
                    json!({"id":tab.id,"host":host.unwrap_or_default(),"title":*tab.title.borrow()})
                })
                .collect();
            return Ok(json!({"tabs":tabs,"active":self.active,"token":self.token}));
        }
        ensure!(r["token"].as_str() == Some(&self.token), "Stale session");
        let id = r["tab"].as_u64().context("Missing AI tab")?;
        if r["panel"] == "close" {
            return self.dispatch(&json!({"action":"close","tab":id}));
        }
        ensure!(
            r["panel"] == "show" && self.tabs.iter().any(|t| t.id == id),
            "Missing AI tab"
        );
        self.preview = Some(id);
        for tab in &self.tabs {
            tab.view.set_visible(tab.id == id)?;
        }
        self.window.set_visible(true);
        self.window.set_minimized(false);
        self.window.set_focus();
        Ok(json!({"shown":true}))
    }
    fn check(&self) -> Result<()> {
        ensure!(
            !self.dir.join("stop").exists() && policy(self.root)? == self.scope,
            "Session revoked"
        );
        Ok(())
    }
    fn open(&mut self, url: &str) -> Result<Value> {
        ensure!(self.tabs.len() < 16, "Tab limit reached");
        let mut access = self.scope.clone();
        if let Some(mode) = access.mode {
            let origin = access.request_origin(url)?;
            if !self.approved.contains(&origin) {
                ensure!(self.approved.len() < 32, "Session site limit reached");
                let rights = match mode {
                    AccessMode::Read => "Только чтение текста страницы.",
                    AccessMode::Confirm => {
                        "Чтение. Нажатия, ввод, снимки и файлы с подтверждением."
                    }
                    AccessMode::Auto => {
                        "Чтение, нажатия, ввод и снимки без запроса. Скачивание с подтверждением."
                    }
                };
                // The native consent belongs to the isolated worker, not the
                // browser window. Give the AI panel a bounded status while
                // this worker is blocked waiting for the human's decision.
                let pending = self.dir.join("pending-site.json");
                write_json(&pending, &json!({"origin":origin,"token":self.token}))?;
                let allowed = confirm(self.name, &origin, "доступ до конца сеанса", rights);
                let _ = fs::remove_file(&pending);
                ensure!(allowed, "Site access denied");
                self.check()?;
                self.approved.push(origin.clone());
            }
            // A grant to another tab cannot expand this document's scope.
            access.origins.push(origin);
        }
        ensure!(access.allows(url), "Origin not allowed");
        let title = Rc::new(RefCell::new(String::new()));
        let loaded = Rc::new(Cell::new(false));
        let world = Rc::new(Cell::new(None));
        let (t, l, w) = (title.clone(), loaded.clone(), world.clone());
        let nav = access.clone();
        let dl = nav.clone();
        let name = self.name.to_owned();
        let path = self.dir.join("downloads");
        let records = self.downloads.clone();
        let view = crate::view::builder(&mut self.context)
            .with_visible(self.preview.is_none())
            .with_focused(false)
            .with_bounds(wry::Rect {
                position: LogicalPosition::new(0., 0.).into(),
                size: LogicalSize::new(1280., 800.).into(),
            })
            .with_navigation_handler(move |url| nav.allows(&url))
            .with_document_title_changed_handler(move |text| {
                *t.borrow_mut() = text.chars().take(256).collect()
            })
            .with_on_page_load_handler(move |event, _| {
                let finished = matches!(event, PageLoadEvent::Finished);
                if !finished {
                    w.set(None);
                }
                l.set(finished);
            })
            .with_download_started_handler(move |url, target| {
                if !dl.downloads || !dl.allows(&url) {
                    return false;
                }
                let Ok(u) = url::Url::parse(&url) else {
                    return false;
                };
                let origin = u.origin().ascii_serialization();
                if dl.confirm || dl.mode.is_some() {
                    // Never run a modal UI message loop inside a WebView2 callback.
                    let session = name.clone();
                    if !thread::spawn(move || confirm(&session, &origin, "скачивание файла", ""))
                        .join()
                        .unwrap_or(false)
                    {
                        return false;
                    }
                }
                let Ok(id) = (unsafe { CoCreateGuid() }) else {
                    return false;
                };
                if fs::create_dir_all(&path).is_err() {
                    return false;
                }
                *target = path.join(format!("{:032x}.download", id.to_u128()));
                true
            })
            .with_download_completed_handler(move |_, path, success| {
                if let Some(path) = path
                    && path.extension().is_some_and(|s| s == "download")
                {
                    let mut records = records.borrow_mut();
                    if records.len() >= 50 {
                        records.remove(0);
                    }
                    records.push(
                        json!({"file":path.file_name().and_then(|f|f.to_str()),"success":success}),
                    );
                }
            })
            .build_as_child(&self.window)?;
        restrict(&view, access.clone())?;
        // A web page can trigger a file input indirectly from another button.
        cdp(
            &view,
            "Page.setInterceptFileChooserDialog",
            json!({"enabled":true}),
        )?;
        let css = crate::plugins::page_css::attach(&view, self.plugins.page_css());
        view.load_url(url)?;
        poll(Duration::from_secs(15), || Ok(loaded.get().then_some(())))?;
        let id = self.next_id;
        self.next_id += 1;
        let tab = Tab {
            access,
            id,
            view,
            title,
            loaded,
            world,
            css,
        };
        tab.origin()?;
        let info = json!({"id":id,"url":tab.view.url()?,"title":*tab.title.borrow()});
        self.tabs.push(tab);
        self.active = Some(id);
        Ok(info)
    }

    fn page(&mut self, request: &Value, action: &str) -> Result<Value> {
        let tab = self
            .tabs
            .iter()
            .find(|t| Some(t.id) == self.active)
            .context("Open a page first")?;
        poll(Duration::from_secs(10), || {
            Ok(tab.loaded.get().then_some(()))
        })?;
        let origin = tab.origin()?;
        let mut args = request.clone();
        args["origin"] = json!(origin);
        match action {
            "inspect" => {
                args["start"] = json!(self.next_ref);
                self.next_ref += 200;
                tab.eval(&args)
            }
            "dom" => {
                let limit = request["limit"].as_u64().unwrap_or(20) as usize;
                ensure!((1..=50).contains(&limit), "Invalid limit");
                let mut result = tab.eval(&args)?;
                bound_dom(&mut result, limit)?;
                Ok(result)
            }
            "screenshot" => {
                ensure!(self.scope.capture, "Screenshots disabled");
                if self.scope.mode == Some(AccessMode::Confirm) {
                    ensure!(
                        confirm(self.name, &origin, "снимок страницы", ""),
                        "Screenshot denied"
                    );
                    self.check()?;
                    ensure!(tab.origin()? == origin, "Page changed");
                }
                let mut shot = cdp(
                    &tab.view,
                    "Page.captureScreenshot",
                    json!({"format":"png","fromSurface":true}),
                )?;
                ensure!(
                    shot["data"].is_string() && tab.origin()? == origin,
                    "Screenshot unavailable"
                );
                Ok(json!({"png":shot["data"].take()}))
            }
            "click" | "type" | "wait" => {
                let interaction = action != "wait";
                ensure!(!interaction || self.scope.interact, "Interaction disabled");
                args["probe"] = json!(true);
                let text = if action == "type" {
                    args["text"].take()
                } else {
                    Value::Null
                };
                let limit = Duration::from_millis(request["timeout_ms"].as_u64().unwrap_or(5000));
                let start = Instant::now();
                loop {
                    self.check()?;
                    let result = tab.eval(&args)?;
                    if interaction && result["retry"] != true {
                        if self.scope.confirm {
                            let verb = if action == "click" {
                                "нажатие"
                            } else {
                                "ввод текста"
                            };
                            ensure!(
                                confirm(
                                    self.name,
                                    &origin,
                                    verb,
                                    result["name"].as_str().unwrap_or("")
                                ),
                                "User denied action"
                            );
                        }
                        self.check()?;
                        args["probe"] = json!(false);
                        if action == "type" {
                            args["text"] = text;
                        }
                        let done = tab.eval(&args)?;
                        ensure!(done["performed"] == true, "Target unavailable");
                        return Ok(done);
                    }
                    if !interaction && result["found"] == true {
                        return Ok(result);
                    }
                    ensure!(start.elapsed() < limit, "Timed out waiting for {action}");
                    thread::sleep(
                        Duration::from_millis(75).min(limit.saturating_sub(start.elapsed())),
                    );
                    pump();
                }
            }
            _ => anyhow::bail!("Unsupported page action"),
        }
    }

    fn dispatch(&mut self, request: &Value) -> Result<Value> {
        self.check()?;
        let action = request["action"].as_str().context("Missing command")?;
        let result = self.execute(request, action);
        let mut entries = log(self.dir);
        let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
        let outcome = if result.is_ok() { "ok" } else { "error" };
        entries.push(format!("{now} {action} {outcome}"));
        entries.drain(..entries.len().saturating_sub(50));
        write_json(&self.dir.join("log.json"), &entries)?;
        result
    }

    fn plugin_command(&mut self, r: &Value, action: &str) -> Result<Value> {
        use crate::plugins::PluginRequest;
        if action == "plugin_validate" {
            return crate::plugins::validate_manifest(
                r["manifest"].as_str().context("Missing manifest")?,
            )
            .map_err(anyhow::Error::msg);
        }
        if action == "plugin_list" {
            return Ok(json!({"plugins":self.plugins.views(self.tabs.len())}));
        }
        ensure!(self.scope.interact, "Plugin changes disabled in read mode");
        let request: PluginRequest = match action {
            "plugin_install" => {
                let raw = r["manifest"].as_str().context("Missing manifest")?;
                let info = agent_plugin_info(raw)?;
                confirm_plugin(self.name, "установку плагина выключенным", &info)?;
                PluginRequest::Install {
                    manifest: raw.to_owned(),
                }
            }
            "plugin_enable" | "plugin_disable" | "plugin_remove" => {
                let id = r["id"].as_str().context("Missing id")?;
                let views = self.plugins.views(self.tabs.len());
                let entry = views
                    .iter()
                    .find(|p| p.id == id)
                    .context("Plugin not installed")?;
                if action == "plugin_enable" {
                    let grants: Vec<String> = serde_json::from_value(r["grants"].clone())?;
                    ensure!(
                        grants.len() == entry.permissions.len()
                            && entry.permissions.iter().all(|p| grants.contains(p)),
                        "Permissions must match manifest"
                    );
                    let info = self.plugins.manifest_info(id).map_err(anyhow::Error::msg)?;
                    ensure!(
                        info["permissions"]
                            .as_array()
                            .is_some_and(|p| p.iter().all(|v| v == "page.css")),
                        "Only page.css plugins are supported in agent sessions"
                    );
                    confirm_plugin(self.name, "включение плагина с указанными правами", &info)?;
                    PluginRequest::Enable {
                        id: id.to_owned(),
                        grants,
                    }
                } else {
                    let verb = if action == "plugin_disable" {
                        "отключение плагина"
                    } else {
                        "удаление плагина"
                    };
                    ensure!(
                        confirm(self.name, "изолированный профиль", verb, id),
                        "User denied action"
                    );
                    if action == "plugin_disable" {
                        PluginRequest::Disable { id: id.to_owned() }
                    } else {
                        PluginRequest::Remove { id: id.to_owned() }
                    }
                }
            }
            _ => anyhow::bail!("Unknown plugin command"),
        };
        self.check()?;
        let previous = self.plugins.page_css();
        self.plugins
            .apply(request, self.tabs.len())
            .map_err(anyhow::Error::msg)?;
        let snapshot = self.plugins.page_css();
        if previous != snapshot {
            for tab in &mut self.tabs {
                tab.css = None;
                tab.css = crate::plugins::page_css::attach(&tab.view, snapshot.clone());
            }
        }
        Ok(json!({"plugins":self.plugins.views(self.tabs.len())}))
    }

    fn execute(&mut self, r: &Value, action: &str) -> Result<Value> {
        match action {
            "plugin_validate" | "plugin_list" | "plugin_install" | "plugin_enable"
            | "plugin_disable" | "plugin_remove" => self.plugin_command(r, action),
            "tabs" => {
                let tabs: Vec<_> = self
                    .tabs
                    .iter()
                    .map(|t| json!({"id":t.id,"url":t.view.url().ok(),"title":*t.title.borrow()}))
                    .collect();
                Ok(json!({"tabs":tabs,"active":self.active}))
            }
            "activate" | "close" => {
                let index = self
                    .tabs
                    .iter()
                    .position(|t| Some(t.id) == r["tab"].as_u64())
                    .context("Unknown tab")?;
                let id = self.tabs[index].id;
                if action == "close" {
                    if self.preview == Some(id) {
                        self.window.set_visible(false);
                        self.preview = None;
                        for t in &self.tabs {
                            let _ = t.view.set_visible(true);
                        }
                    }
                    self.tabs.remove(index);
                    if self.active == Some(id) {
                        self.active = self.tabs.last().map(|t| t.id);
                    }
                } else {
                    self.active = Some(id);
                }
                Ok(json!({"active":self.active}))
            }
            "open" => self.open(r["url"].as_str().context("Missing URL")?),
            "downloads" => Ok(json!({"downloads":*self.downloads.borrow()})),
            "log" => Ok(json!({"log":log(self.dir)})),
            #[cfg(feature = "skydive")]
            "run" => {
                ensure!(self.scope.pilot, "Skydive disabled");
                crate::plugins::skydive::run(
                    r["steps"].as_array().context("Missing steps")?,
                    |step| self.dispatch(step),
                )
            }
            _ => self.page(r, action),
        }
    }
}

pub fn serve(root: &Path, dir: &Path, name: &str) -> Result<()> {
    let scope = policy(root)?;
    ensure!(scope.enabled, "Agent disabled");
    fs::create_dir_all(dir)?;
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("host.lock"))?;
    lock.try_lock()?;
    let stop = dir.join("stop");
    if stop.try_exists()? {
        fs::remove_file(&stop)?;
    }
    let pending = dir.join("pending-site.json");
    if pending.try_exists()? {
        fs::remove_file(&pending)?;
    }
    let events = EventLoop::new();
    let window = WindowBuilder::new()
        .with_title(format!("Lightning · ИИ · {name}"))
        .with_resizable(false)
        .with_visible(false)
        .with_inner_size(LogicalSize::new(1280., 800.))
        .build(&events)?;
    use tao::platform::windows::WindowExtWindows;
    use windows::Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        UI::Shell::{DefSubclassProc, SetWindowSubclass},
    };
    unsafe extern "system" fn hide_preview(
        hwnd: HWND,
        msg: u32,
        w: WPARAM,
        l: LPARAM,
        _: usize,
        _: usize,
    ) -> LRESULT {
        unsafe {
            if msg == WM_CLOSE {
                let _ = ShowWindow(hwnd, SW_HIDE);
                return LRESULT(0);
            }
            DefSubclassProc(hwnd, msg, w, l)
        }
    }
    ensure!(
        unsafe { SetWindowSubclass(HWND(window.hwnd() as _), Some(hide_preview), 74, 0) }.as_bool(),
        "Preview unavailable"
    );
    let mut host = Host {
        token: format!("{:032x}", unsafe { CoCreateGuid()? }.to_u128()),
        preview: None,
        root,
        dir,
        name,
        scope: scope.clone(),
        approved: Vec::new(),
        tabs: vec![],
        active: None,
        next_id: 1,
        next_ref: (unsafe { CoCreateGuid()? }.to_u128() as u32) as u64 + 1,
        downloads: Rc::default(),
        context: WebContext::new(Some(dir.join("webview"))),
        plugins: crate::plugins::Registry::open_with_loading(dir, scope.interact),
        window,
    };
    let rx = pipe::listen(dir)?;
    // A pending native confirmation or stuck renderer must never prevent Stop.
    let root = root.to_owned();
    let (revoke, revoked) = mpsc::channel();
    thread::spawn(move || {
        loop {
            thread::sleep(Duration::from_millis(250));
            if stop.exists() || policy(&root).ok().as_ref() != Some(&scope) {
                // Prefer closing WebViews on their STA. Fall back if e.g. a
                // confirmation dialog is blocking normal message processing.
                let _ = revoke.send(());
                thread::sleep(Duration::from_millis(1200));
                std::process::exit(0);
            }
        }
    });
    let mut idle = Instant::now();
    while idle.elapsed() < Duration::from_secs(600) && revoked.try_recv().is_err() {
        pump();
        match rx.recv_timeout(Duration::from_millis(20)) {
            Ok((mut request, reply)) => {
                let result = if request.get("panel").is_some() {
                    host.panel(&request)
                } else {
                    protocol::validate(&mut request, false).and_then(|()| host.dispatch(&request))
                };
                let _ = reply.send(match result {
                    Ok(value) => json!({"result":value}),
                    Err(err) => json!({"error":format!("{err:#}")}),
                });
                if request["panel"] != "list" {
                    idle = Instant::now();
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
    Ok(())
}
