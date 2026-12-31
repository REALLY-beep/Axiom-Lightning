//! Окна и вкладки. UI и сайты — отдельные дочерние окна одного tao::Window.
use anyhow::{Context, Result, ensure};
use serde_json::json;
use tao::{
    dpi::{LogicalPosition, LogicalSize},
    event_loop::EventLoopWindowTarget,
    platform::windows::WindowBuilderExtWindows,
    window::{Window, WindowBuilder, WindowId},
};
use wry::{Rect, WebContext, WebView, WebViewExtWindows};

use crate::{
    ipc::{self, Command},
    plugins::Registry,
    profile::{Layout, SavedTab, SavedWindow, Search, Section, Session, Theme},
    security, updates,
    view::{self, Message, Proxy},
};

pub type Target = EventLoopWindowTarget<(WindowId, Message)>;

struct Tab {
    id: u64,
    url: String,
    title: String,
    favicon: Option<String>,
    preferences: Option<Section>,
    loading: bool,
    #[cfg(feature = "network-monitor")]
    traffic: Option<crate::traffic::Subscription>,
    #[cfg(feature = "adblock")]
    adblock: Option<crate::plugins::adblock::Subscription>,
    page_css: Option<crate::plugins::page_css::Subscription>,
    view: Option<WebView>,
}

impl Tab {
    fn new(id: u64, saved: SavedTab) -> Self {
        Self {
            id,
            url: saved.url,
            title: saved.title,
            favicon: None,
            preferences: saved.preferences,
            loading: false,
            #[cfg(feature = "network-monitor")]
            traffic: None,
            #[cfg(feature = "adblock")]
            adblock: None,
            page_css: None,
            view: None,
        }
    }

    fn summary(&self) -> serde_json::Value {
        json!({
            "id":self.id,"title":self.title,"url":self.url,"preferences":self.preferences,
            "loading":self.loading,"sleeping":self.sleeping()
        })
    }

    fn change_message(&self) -> serde_json::Value {
        json!({"type":"tab","tab":self.summary()})
    }

    fn sleeping(&self) -> bool {
        self.view.is_none() && !self.url.is_empty()
    }
}

/// Окно всегда содержит хотя бы одну вкладку. Порядок полей важен для Drop:
/// сначала страницы и оболочка, затем родительское окно.
pub struct Win {
    overlay: Option<crate::overlay::Overlay>,
    tabs: Vec<Tab>,
    active: usize,
    next: u64,
    shown: Option<u64>,
    content: Option<Rect>,
    ready: bool,
    maximized: std::cell::Cell<bool>,
    minimized: std::cell::Cell<bool>,
    #[cfg(feature = "network-monitor")]
    last_speed: Option<(bool, u64, u64)>,
    startup: std::ops::Range<u64>,
    ui: WebView,
    pub window: Window,
}

impl Win {
    fn new(
        target: &Target,
        engine: &mut Engine,
        saved: SavedWindow,
        pages: Vec<SavedTab>,
        urls: &[String],
    ) -> Result<Self> {
        let window = WindowBuilder::new()
            .with_title("Axiom Lightning")
            .with_inner_size(LogicalSize::new(1280., 820.))
            .with_min_inner_size(LogicalSize::new(620., 400.))
            .with_decorations(false)
            .with_undecorated_shadow(true)
            .with_visible(false)
            .with_maximized(saved.maximized)
            .build(target)?;
        let ui = view::shell(&window, &mut engine.ctx, engine.proxy.clone())?;
        let _ = crate::desktop::tray(&window, "Axiom Lightning · Нажмите для возврата");
        crate::desktop::receive_launches(&window, engine.proxy.clone())?;
        let mut tabs: Vec<_> = pages
            .into_iter()
            .enumerate()
            .map(|(i, t)| Tab::new(i as u64 + 1, t))
            .collect();
        let mut active = saved.active;
        let mut startup = (active as u64 + 1)..(active as u64 + 2);
        // Ссылки командной строки добавляем к сессии, не затрагивая её прочие вкладки.
        if !urls.is_empty() {
            if tabs.len() == 1 && tabs[0].url.is_empty() && tabs[0].preferences.is_none() {
                tabs.clear();
            }
            active = tabs.len();
            for url in urls {
                tabs.push(Tab::new(tabs.len() as u64 + 1, SavedTab::new(url, "")));
            }
            startup = (active as u64 + 1)..(tabs.len() as u64 + 1);
        }
        let next = tabs.len() as u64 + 1;
        Ok(Self {
            overlay: None,
            tabs,
            active,
            next,
            shown: None,
            content: None,
            ready: false,
            maximized: std::cell::Cell::new(false),
            minimized: std::cell::Cell::new(false),
            #[cfg(feature = "network-monitor")]
            last_speed: None,
            startup,
            ui,
            window,
        })
    }

    fn open(
        &mut self,
        index: usize,
        engine: &mut Engine,
        _plugins: &Registry,
        private: bool,
    ) -> Result<()> {
        let tab = &mut self.tabs[index];
        if !tab.sleeping() {
            return Ok(());
        }
        ensure!(security::valid_url(&tab.url), "Недопустимый адрес");
        #[cfg(feature = "adblock")]
        let dnr_attempted = engine.try_dnr(&self.window, &_plugins.adblock);
        #[cfg(feature = "adblock")]
        let page = if let Some(dnr) = &mut engine.dnr {
            // A temporary experimental context remains separate for the current
            // process even after switching filtering back to the native engine.
            view::page(&self.window, &mut dnr.ctx, &engine.proxy, tab.id, true)
        } else {
            view::page(&self.window, &mut engine.ctx, &engine.proxy, tab.id, false)
        };
        #[cfg(not(feature = "adblock"))]
        let page = view::page(&self.window, &mut engine.ctx, &engine.proxy, tab.id, false);
        let page =
            page.context("Не удалось создать вкладку. Проверьте версию WebView2 Runtime.")?;
        security::permission_filter(&page, engine.deny_permissions.clone())?;
        #[cfg(feature = "network-monitor")]
        let traffic = _plugins
            .network
            .as_ref()
            .and_then(|m| crate::traffic::Subscription::attach(&page, m.counters.clone()).ok());
        #[cfg(feature = "adblock")]
        let adblock = _plugins.adblock.attach(&page);
        // Incognito must not inherit page styling from the normal profile,
        // even if a plugin directory happens to be reachable there.
        let page_css = if private {
            None
        } else {
            crate::plugins::page_css::attach(&page, _plugins.page_css())
        };
        if index != self.active || self.minimized.get() {
            view::background(&page, true);
        }
        page.load_url(&tab.url)?;
        #[cfg(feature = "adblock")]
        {
            tab.adblock = adblock;
        }
        tab.page_css = page_css;
        #[cfg(feature = "network-monitor")]
        {
            tab.traffic = traffic;
        }
        tab.loading = true;
        tab.view = Some(page);
        #[cfg(feature = "adblock")]
        if dnr_attempted {
            self.send(_plugins.adblock.status());
        }
        Ok(())
    }

    fn add(&mut self, saved: SavedTab) {
        self.active = self.tabs.len();
        self.tabs.push(Tab::new(self.next, saved));
        self.next += 1;
    }

    /// Удаляем только указанную вкладку. Отложенные события для закрытой
    /// страницы игнорируются благодаря неповторяемым в окне номерам.
    fn remove(&mut self, index: usize) {
        if index == self.active {
            self.overlay = None;
        }
        self.tabs.remove(index);
        if self.active > index || self.active == self.tabs.len() {
            self.active = self.active.saturating_sub(1);
        }
    }

    fn visible_page(&self, id: u64) -> bool {
        self.shown == Some(id) && self.tabs[self.active].id == id
    }

    /// При смене вкладки сначала убираем прежний WebView.
    fn place(&mut self, focus: bool) {
        let tab = &self.tabs[self.active];
        let visible = tab.view.as_ref().zip(self.content);
        let next = visible.map(|_| tab.id);
        if self.shown != next {
            self.overlay = None;
        }
        if let Some(previous) = self.shown
            && Some(previous) != next
            && let Some(view) = self
                .tabs
                .iter()
                .find(|t| t.id == previous)
                .and_then(|t| t.view.as_ref())
        {
            let _ = view.set_visible(false);
            view::background(view, true);
        }
        if let Some((page, rect)) = visible {
            let _ = page.set_bounds(rect);
            if self.shown != next {
                view::background(page, self.minimized.get());
                let _ = page.set_visible(true);
            }
            if focus && self.overlay.is_none() {
                let _ = page.focus();
            }
        } else if focus || self.shown.is_some() {
            let _ = self.ui.focus();
        }
        self.shown = next;
    }

    fn send(&self, message: serde_json::Value) {
        if self.ready {
            let _ = self
                .ui
                .evaluate_script(&format!("window.lightning.receive({message})"));
        }
    }

    pub fn notice(&self, text: &str) {
        self.send(json!({"type":"notice","text":text}));
    }

    fn focus_address(&self) {
        let _ = self.ui.focus();
        self.send(json!({"type":"focus_address"}));
    }

    fn snapshot(&self, layout: Layout, theme: Theme, search: Search, plugins: &Registry) {
        if !self.ready {
            return;
        }
        let tabs: Vec<_> = self.tabs.iter().map(Tab::summary).collect();
        self.maximized.set(self.window.is_maximized());
        self.set_title();
        self.send(json!({
            "type":"state","tabs":tabs,"active":self.tabs[self.active].id,
            "layout":layout,"theme":theme,"search":search,"maximized":self.maximized.get(),
            "plugins":plugins.views(tabs.len()),"networkMonitor":plugins.network_enabled()
        }));
    }

    fn set_title(&self) {
        let active = &self.tabs[self.active];
        let title = if active.title.is_empty() {
            "Axiom Lightning".into()
        } else {
            format!("{} — Axiom Lightning", active.title)
        };
        self.window.set_title(&title);
    }

    // Page events do not affect tab order, the active ID or registered plugins.
    fn tab_changed(&self, index: usize) {
        if !self.ready {
            return;
        }
        if index == self.active {
            self.set_title();
        }
        self.send(self.tabs[index].change_message());
    }
}

struct Engine {
    deny_permissions: std::rc::Rc<std::cell::Cell<bool>>,
    ctx: WebContext,
    proxy: Proxy,
    #[cfg(feature = "adblock")]
    dnr_startup: bool,
    #[cfg(feature = "adblock")]
    dnr: Option<crate::plugins::adblock::dnr::Session>,
}
#[cfg(feature = "adblock")]
impl Engine {
    fn try_dnr(&mut self, window: &Window, plugin: &crate::plugins::adblock::Plugin) -> bool {
        if !self.dnr_startup {
            return false;
        }
        self.dnr_startup = false;
        if !plugin.dnr_requested() {
            return false;
        }
        if !plugin.dnr_data_ready() {
            plugin.dnr_runtime(
                false,
                false,
                false,
                Some(
                    "Расширенные данные не проверены; DNR не запущен, работают базовые правила"
                        .into(),
                ),
            );
            return true;
        }
        match crate::plugins::adblock::dnr::Session::start(window, &plugin.settings.exceptions) {
            Ok(session) => {
                plugin.dnr_runtime(true, true, true, None);
                self.dnr = Some(session);
            }
            Err(e) => plugin.dnr_runtime(
                false,
                false,
                false,
                Some(format!(
                    "DNR не запущен. Используется нативный AdBlock. {e}"
                )),
            ),
        }
        true
    }
    fn stop_dnr(
        &mut self,
        plugin: &crate::plugins::adblock::Plugin,
        fallback: Option<String>,
    ) -> Result<()> {
        let Some(session) = self.dnr.as_mut() else {
            return Ok(());
        };
        if !session.active() {
            return Ok(());
        }
        match session.deactivate() {
            Ok(cleanup) => {
                let supported = fallback.is_none();
                plugin.dnr_runtime(supported, false, true, fallback.or(cleanup));
                Ok(())
            }
            Err(e) => {
                plugin.dnr_runtime(
                    true,
                    true,
                    true,
                    Some(format!(
                        "Не удалось подтвердить отключение DNR. Перезапустите браузер. {e}"
                    )),
                );
                Err(e)
            }
        }
    }
}

pub struct Browser {
    library: crate::library::Library,
    root: std::path::PathBuf,
    pub updater: updates::Updater,
    wins: Vec<Win>,
    engine: Engine,
    layout: Layout,
    theme: Theme,
    search: Search,
    plugins: Registry,
    #[cfg(not(feature = "network-monitor"))]
    saved_monitor: Option<bool>,
}

impl Browser {
    pub fn new(
        target: &Target,
        proxy: Proxy,
        profile: &crate::profile::Profile,
        session: Session,
        urls: &[String],
    ) -> Result<Self> {
        let root = &profile.root;
        let library = crate::library::Library::open(profile)?;
        view::configure(profile.private, library.enabled("dns"));
        let deny_permissions = std::rc::Rc::new(std::cell::Cell::new(library.deny_permissions()));
        let plugins = Registry::open(root);
        #[cfg(feature = "adblock")]
        plugins.adblock.dnr_scope(profile.private);
        #[cfg(feature = "adblock")]
        let dnr_startup = plugins.adblock.dnr_requested();
        let mut app = Self {
            library,
            root: root.to_owned(),
            updater: updates::Updater::new(session.updates.clone(), profile),
            wins: Vec::new(),
            engine: Engine {
                deny_permissions,
                ctx: WebContext::new(Some(root.join("webview"))),
                proxy,
                #[cfg(feature = "adblock")]
                dnr_startup,
                #[cfg(feature = "adblock")]
                dnr: None,
            },
            layout: session.layout,
            theme: session.theme,
            search: session.search,
            plugins,
            #[cfg(not(feature = "network-monitor"))]
            saved_monitor: session.network_monitor,
        };
        #[cfg(feature = "network-monitor")]
        if session.network_monitor.unwrap_or(true) {
            app.plugins.network = Some(crate::plugins::network::Monitor::new());
        }
        for (i, (saved, pages)) in session.restore().into_iter().enumerate() {
            let links = if i == 0 { urls } else { &[] };
            app.wins
                .push(Win::new(target, &mut app.engine, saved, pages, links)?);
        }
        Ok(app)
    }

    pub fn session(&self) -> Session {
        let mut session = Session {
            #[cfg(feature = "network-monitor")]
            network_monitor: self.plugins.network_enabled(),
            #[cfg(not(feature = "network-monitor"))]
            network_monitor: self.saved_monitor,
            updates: self.updater.prefs.clone(),
            layout: self.layout,
            theme: self.theme,
            search: self.search,
            ..Default::default()
        };
        for win in &self.wins {
            session.windows.push(SavedWindow {
                tabs: win.tabs.len(),
                active: win.active,
                maximized: win.window.is_maximized(),
            });
            session
                .tabs
                .extend(win.tabs.iter().map(|t| match t.preferences {
                    Some(section) => SavedTab::preferences(section),
                    None => SavedTab::new(&t.url, &t.title),
                }));
        }
        session
    }

    pub fn by_id(&self, id: WindowId) -> Option<&Win> {
        self.wins.iter().find(|w| w.window.id() == id)
    }

    pub fn ready(&self) -> bool {
        self.wins.iter().any(|w| w.ready)
    }

    #[cfg(feature = "network-monitor")]
    pub fn network_tick(&mut self, now: std::time::Instant) -> Option<std::time::Instant> {
        let monitor = self.plugins.network.as_mut()?;
        if let Some((down, up)) = monitor.sample(now) {
            let available = self.wins.iter().flat_map(|w| &w.tabs).all(|tab| {
                tab.view.is_none() || tab.traffic.as_ref().is_some_and(|sub| sub.ready())
            });
            let sample = json!({"type":"network","down":available.then_some(down),"up":available.then_some(up)});
            for win in &mut self.wins {
                if win.ready && win.last_speed != Some((available, down, up)) {
                    win.send(sample.clone());
                    win.last_speed = Some((available, down, up));
                }
            }
        }
        Some(monitor.deadline())
    }

    #[cfg(feature = "network-monitor")]
    fn set_network_monitor(&mut self, enabled: bool) {
        if self.plugins.network.is_some() == enabled {
            return;
        }
        self.plugins.network = enabled.then(crate::plugins::network::Monitor::new);
        for win in &mut self.wins {
            win.last_speed = None;
            for tab in &mut win.tabs {
                tab.traffic = tab
                    .view
                    .as_ref()
                    .zip(self.plugins.network.as_ref())
                    .and_then(|(page, m)| {
                        crate::traffic::Subscription::attach(page, m.counters.clone()).ok()
                    });
            }
            win.snapshot(self.layout, self.theme, self.search, &self.plugins);
        }
    }

    fn update_status(&self) {
        let status = self.updater.state();
        for win in &self.wins {
            if win.ready {
                win.send(status.clone());
            }
        }
    }

    pub fn check_updates(&mut self) {
        if let Some(win) = self.wins.first() {
            self.updater
                .automatic(win.window.id(), self.engine.proxy.clone());
            self.update_status();
        }
    }

    pub fn install_update(
        &mut self,
        id: WindowId,
        profile: &crate::profile::Profile,
    ) -> Result<bool> {
        let result = self.confirm_and_install(id, profile);
        if result.is_err() {
            self.updater.install_error();
            self.update_status();
        }
        result
    }

    fn confirm_and_install(&self, id: WindowId, profile: &crate::profile::Profile) -> Result<bool> {
        use windows::Win32::UI::WindowsAndMessaging::{
            IDYES, MB_DEFBUTTON2, MB_ICONQUESTION, MB_YESNO, MessageBoxW,
        };
        use windows_core::HSTRING;
        let Some(win) = self.by_id(id) else {
            return Ok(false);
        };
        let Some(package) = self.updater.package.as_ref() else {
            return Ok(false);
        };
        if win.tabs[win.active].preferences != Some(Section::Updates) {
            return Ok(false);
        }
        let text = HSTRING::from(format!(
            "Установить Lightning {} и перезапустить браузер?\n\nВсе окна закроются. Вкладки восстановятся, но несохранённый текст на сайтах может быть потерян.",
            package.version
        ));
        // SAFETY: message and title remain valid for the entire modal call.
        let answer = unsafe {
            MessageBoxW(
                None,
                &text,
                &HSTRING::from("Обновление Axiom Lightning"),
                MB_YESNO | MB_DEFBUTTON2 | MB_ICONQUESTION,
            )
        };
        if answer != IDYES {
            return Ok(false);
        }
        profile
            .save(&self.session())
            .context("Обновление отменено. Не удалось сохранить вкладки")?;
        updates::install::launch(package, &profile.root)
            .context("Не удалось установить обновление. Проверьте доступ к папке браузера")?;
        Ok(true)
    }

    pub fn warn_save(&self) {
        for win in &self.wins {
            win.notice("Не удалось сохранить сессию. Проверьте доступ к папке профиля.");
        }
    }

    pub fn resize(&self, id: WindowId) {
        if let Some(win) = self.by_id(id) {
            let minimized = win.window.is_minimized();
            if win.minimized.replace(minimized) != minimized {
                view::background(&win.ui, minimized);
                if let Some(page) = &win.tabs[win.active].view {
                    view::background(page, minimized);
                }
            }
            if minimized {
                return;
            }
            view::resize_shell(&win.window, &win.ui);
            let maximized = win.window.is_maximized();
            if win.maximized.replace(maximized) != maximized {
                win.send(json!({"type":"window","maximized":maximized}));
            }
        }
    }

    /// События хоста всегда приходят вместе с идентификатором реального окна.
    /// Возвращает true только когда закрывают последнее окно.
    pub fn dispatch(&mut self, target: &Target, id: WindowId, msg: Message) -> Result<bool> {
        // An outstanding check belongs to the profile, even if its window closed.
        if let Message::Update(outcome) = msg {
            self.updater.finish(outcome);
            self.update_status();
            return Ok(false);
        }
        let Some(index) = self.wins.iter().position(|w| w.window.id() == id) else {
            return Ok(false);
        };
        let win = &mut self.wins[index];
        let existing_tab = matches!(
            msg,
            Message::Shell(Command::Activate { .. })
                | Message::Shortcut(_, Command::Activate { .. })
        );
        let cmd = match msg {
            Message::Ai(data) => {
                if !self.library.private {
                    win.send(data);
                }
                return Ok(false);
            }
            Message::Download(name, status) => {
                self.library.download(name, status);
                let model = self.library.status();
                for other in &self.wins {
                    other.send(model.clone());
                }
                return Ok(false);
            }
            Message::Favicon(tab_id, data) => {
                if let Some(tab) = win.tabs.iter_mut().find(|tab| tab.id == tab_id)
                    && tab.favicon != data
                {
                    tab.favicon = data;
                    let message = json!({"type":"favicon","id":tab_id,"data":tab.favicon});
                    win.send(message);
                }
                return Ok(false);
            }
            Message::LaunchUrl(url) => {
                ensure!(security::valid_url(&url), "Некорректный адрес");
                win.add(SavedTab::new(&url, ""));
                Command::Activate {
                    id: win.tabs[win.active].id,
                }
            }
            Message::Shell(cmd) => cmd,
            Message::DismissPopup => {
                win.send(json!({"type":"dismiss_popup"}));
                return Ok(false);
            }
            // Не задерживать первый кадр оболочки и обработку клавиатуры
            // из-за серии URL из командной строки. Между событиями вкладки
            // можно закрыть — ищем их по номеру, не по позиции в списке.
            Message::WakeNext => {
                let Some(tab_id) = win.startup.next() else {
                    return Ok(false);
                };
                if !win.startup.is_empty() {
                    let _ = self.engine.proxy.send_event((id, Message::WakeNext));
                }
                if let Some(at) = win.tabs.iter().position(|t| t.id == tab_id && t.sleeping()) {
                    win.open(at, &mut self.engine, &self.plugins, self.library.private)?;
                    if at == win.active {
                        win.place(true);
                    }
                    win.tab_changed(at);
                }
                return Ok(false);
            }
            Message::Shortcut(tab, cmd) if win.visible_page(tab) => cmd,
            Message::Notice(text) => {
                win.notice(text);
                return Ok(false);
            }
            Message::Popup(tab, url) if win.visible_page(tab) && security::valid_url(&url) => {
                win.add(SavedTab::new(&url, ""));
                Command::Activate {
                    id: win.tabs[win.active].id,
                }
            }
            Message::Shortcut(..) | Message::Popup(..) | Message::Update(_) => return Ok(false),
            Message::Title(id, _) | Message::Load(id, _) | Message::Source(id) => {
                let Some(at) = win.tabs.iter().position(|t| t.id == id) else {
                    return Ok(false);
                };
                let tab = &mut win.tabs[at];
                match msg {
                    Message::Title(_, title) => tab.title = title,
                    Message::Load(_, started) => {
                        tab.loading = started;
                        if !started
                            && self.library.enabled("dark")
                            && let Some(v) = &tab.view
                        {
                            let _ = crate::plugins::tools::set_dark(v, true);
                        }
                    }
                    _ => {}
                }
                if let Some(page) = &tab.view
                    && let Ok(raw) = page.url()
                    && security::valid_url(&raw)
                {
                    tab.url = raw;
                }
                win.tab_changed(at);
                return Ok(false);
            }
        };
        let mut selection_only = false;
        let mut all = false;
        let mut focus = false;
        let mut notice = None;
        let mut refresh_page_css = false;
        if self.library.private
            && matches!(
                &cmd,
                Command::AgentConfig { .. }
                    | Command::AgentStatus
                    | Command::AgentStop { .. }
                    | Command::Plugin { .. }
            )
        {
            return Ok(false);
        }
        match cmd {
            Command::AiStatus | Command::AiTab { .. } => {
                if !self.library.private {
                    use crate::agent::panel::{Action, refresh};
                    let action = if let Command::AiTab {
                        session,
                        token,
                        tab,
                        action,
                    } = cmd
                    {
                        Some(Action {
                            session,
                            token,
                            tab,
                            action,
                        })
                    } else {
                        None
                    };
                    refresh(&self.root, self.engine.proxy.clone(), id, action);
                }
                return Ok(false);
            }
            Command::Core { action, value } => {
                use crate::plugins::tools;
                let tab = &win.tabs[win.active];
                match action.as_str() {
                    "history_panel" | "downloads_panel" => win.send(
                        json!({"type":"core_panel","panel":action.trim_end_matches("_panel")}),
                    ),
                    "tool" => {
                        ensure!(self.library.enabled(&value), "Сначала включите инструмент");
                        let proxy = self.engine.proxy.clone();
                        tools::set_notifier(move |text| {
                            let _ = proxy.send_event((id, Message::Notice(text)));
                        });
                        let url = match tools::entry_url(&value) {
                            Some(entry) => Some(entry.to_owned()),
                            None => tools::invoke(
                                &value,
                                tab.view.as_ref().context("Откройте сайт")?,
                                &tab.url,
                                &crate::desktop::downloads()?,
                            )?,
                        };
                        if let Some(url) = url {
                            ensure!(security::valid_url(&url), "Некорректный адрес");
                            win.add(SavedTab::new(&url, ""));
                            win.open(
                                win.active,
                                &mut self.engine,
                                &self.plugins,
                                self.library.private,
                            )?;
                            win.place(true);
                            win.snapshot(self.layout, self.theme, self.search, &self.plugins);
                        }
                    }
                    _ => {
                        if let Err(error) =
                            self.library.apply(&action, &value, &tab.title, &tab.url)
                        {
                            win.send(self.library.status());
                            return Err(error);
                        }
                        self.engine
                            .deny_permissions
                            .set(self.library.deny_permissions());
                        if action == "install_site" {
                            win.notice("Ярлык приложения создан на рабочем столе");
                        }
                        if action == "tool_toggle" && value == "dns" {
                            win.notice("Перезапустите Lightning для изменения DNS");
                        }
                        let state = self.library.status();
                        for other in &self.wins {
                            if action == "tool_toggle" && value == "dark" {
                                for page in other.tabs.iter().filter_map(|t| t.view.as_ref()) {
                                    let _ = tools::set_dark(page, self.library.enabled("dark"));
                                }
                            }
                            other.send(state.clone());
                        }
                    }
                }
                return Ok(false);
            }
            Command::Ready => {
                #[cfg(feature = "network-monitor")]
                {
                    win.last_speed = None;
                }
                if !win.ready {
                    let _ = self.engine.proxy.send_event((id, Message::WakeNext));
                }
                win.ready = true;
                win.window.set_visible(true);
                let _ = win.ui.focus();
                win.snapshot(self.layout, self.theme, self.search, &self.plugins);
                for tab in &win.tabs {
                    if let Some(data) = &tab.favicon {
                        win.send(json!({"type":"favicon","id":tab.id,"data":data}));
                    }
                }
                win.send(self.updater.state());
                win.send(self.library.status());
                if !self.library.private {
                    if self.root.join("agent-policy.json").is_file() {
                        crate::agent::panel::refresh(
                            &self.root,
                            self.engine.proxy.clone(),
                            id,
                            None,
                        );
                    } else {
                        win.send(json!({"type":"ai_tabs","enabled":false,"sessions":[]}));
                    }
                }
                #[cfg(feature = "adblock")]
                win.send(self.plugins.adblock.status());
                return Ok(false);
            }
            #[cfg(feature = "adblock")]
            Command::AdblockStatus => {
                win.send(self.plugins.adblock.status());
                return Ok(false);
            }
            #[cfg(feature = "adblock")]
            Command::AdblockDnr { enabled } => {
                let plugin = &self.plugins.adblock;
                let was_active = plugin.dnr_active();
                if !enabled
                    && was_active
                    && let Err(e) = self.engine.stop_dnr(plugin, None)
                {
                    let mut status = plugin.status();
                    status["error"] = json!(e.to_string());
                    win.send(status);
                    return Ok(false);
                }
                let save_error = plugin.request_dnr(&self.root, enabled).err();
                if was_active && !plugin.dnr_active() {
                    for other in &mut self.wins {
                        for tab in &mut other.tabs {
                            tab.adblock = None;
                            tab.adblock = tab.view.as_ref().and_then(|v| plugin.attach(v));
                        }
                    }
                }
                let mut status = plugin.status();
                if let Some(e) = save_error {
                    status["error"] = json!(e.to_string());
                }
                for other in &self.wins {
                    other.send(status.clone());
                }
                return Ok(false);
            }
            #[cfg(feature = "adblock")]
            Command::AdblockToggle { .. } | Command::AdblockExceptions { .. } => {
                let plugin = &mut self.plugins.adblock;
                let previous = plugin.settings.clone();
                let mut settings = previous.clone();
                match cmd {
                    Command::AdblockToggle { enabled } => settings.enabled = enabled,
                    Command::AdblockExceptions { exceptions } => settings.exceptions = exceptions,
                    _ => unreachable!(),
                }
                let settings = match settings.normalize() {
                    Ok(settings) => settings,
                    Err(e) => {
                        let mut status = plugin.status();
                        status["error"] = json!(e.to_string());
                        win.send(status);
                        return Ok(false);
                    }
                };
                if plugin.dnr_active() {
                    let fallback = if !settings.enabled {
                        Some(None)
                    } else if settings.exceptions != previous.exceptions {
                        self.engine.dnr.as_ref().context("Нет активной сессии DNR")?.apply(&settings.exceptions,false).err()
                                .map(|e|Some(format!("DNR не подтвердил исключения. Используется нативный AdBlock. {e}")))
                    } else {
                        None
                    };
                    if let Some(reason) = fallback
                        && let Err(e) = self.engine.stop_dnr(plugin, reason)
                    {
                        let mut status = plugin.status();
                        status["error"] = json!(e.to_string());
                        win.send(status);
                        return Ok(false);
                    }
                }
                if let Err(e) = plugin.configure(&self.root, settings, true) {
                    // If the browser updated dynamic exceptions but could not
                    // save settings, restore the prior policy or deactivate DNR.
                    if plugin.dnr_active()
                        && let Some(session) = &self.engine.dnr
                        && let Err(rollback) = session.apply(&previous.exceptions, false)
                    {
                        let _ = self.engine.stop_dnr(
                            plugin,
                            Some(format!(
                                "DNR не подтвердил восстановление исключений. {rollback}"
                            )),
                        );
                    }
                    let mut status = plugin.status();
                    status["error"] = json!(e.to_string());
                    win.send(status);
                    // Reattach if DNR was stopped while handling this change.
                    for other in &mut self.wins {
                        for tab in &mut other.tabs {
                            tab.adblock = None;
                            tab.adblock = tab.view.as_ref().and_then(|v| plugin.attach(v));
                        }
                    }
                    return Ok(false);
                }
                for other in &mut self.wins {
                    for tab in &mut other.tabs {
                        tab.adblock = None;
                        tab.adblock = tab.view.as_ref().and_then(|v| plugin.attach(v));
                    }
                }
                for other in &self.wins {
                    other.send(plugin.status());
                }
                return Ok(false);
            }
            Command::AgentStatus => {
                win.send(crate::agent::status(&self.root));
                return Ok(false);
            }
            Command::AgentConfig { policy } => {
                crate::agent::save(&self.root, policy)?;
                win.notice("Настройки агента сохранены");
                for other in &self.wins {
                    other.send(crate::agent::status(&self.root));
                    crate::agent::panel::refresh(
                        &self.root,
                        self.engine.proxy.clone(),
                        other.window.id(),
                        None,
                    );
                }
                return Ok(false);
            }
            Command::AgentStop { session } => {
                crate::agent::stop(&self.root, &session)?;
                crate::agent::panel::refresh(&self.root, self.engine.proxy.clone(), id, None);
                win.send(crate::agent::status(&self.root));
                return Ok(false);
            }
            Command::CheckUpdates | Command::DownloadUpdate => {
                self.updater.start(
                    id,
                    self.engine.proxy.clone(),
                    matches!(cmd, Command::DownloadUpdate),
                );
                self.update_status();
                return Ok(false);
            }
            Command::AutoUpdates { enabled } => {
                self.updater.prefs.auto_updates = enabled;
                self.update_status();
                return Ok(false);
            }
            Command::SetUpdateChannel { channel } => {
                match updates::UpdateChannel::parse(&channel) {
                    Some(channel) => {
                        self.updater.set_channel(channel);
                        self.update_status();
                    }
                    None => win.notice("Неизвестный канал обновлений."),
                }
                return Ok(false);
            }
            Command::InstallUpdate => return Ok(false),
            #[cfg(feature = "network-monitor")]
            Command::NetworkMonitor { enabled } => {
                self.set_network_monitor(enabled);
                return Ok(false);
            }
            Command::Layout {
                x,
                y,
                width,
                height,
                popup,
            } => {
                let size = win
                    .window
                    .inner_size()
                    .to_logical::<u32>(win.window.scale_factor());
                let w = width.min(size.width.saturating_sub(x));
                let h = height.min(size.height.saturating_sub(y));
                win.overlay = None;
                win.content = (w > 0 && h > 0).then(|| Rect {
                    position: LogicalPosition::new(x as f64, y as f64).into(),
                    size: LogicalSize::new(w as f64, h as f64).into(),
                });
                win.place(false);
                if let Some(rect) = popup
                    && win.shown.is_some()
                    && let Some(page) = &win.tabs[win.active].view
                {
                    match crate::overlay::Overlay::open(
                        page,
                        rect,
                        win.window.scale_factor(),
                        id,
                        self.engine.proxy.clone(),
                    ) {
                        Ok(overlay) => {
                            win.overlay = Some(overlay);
                            let _ = win.ui.focus();
                        }
                        Err(_) => {
                            win.send(json!({"type":"dismiss_popup"}));
                            win.notice("Не удалось отобразить меню поверх страницы.");
                        }
                    }
                }
                return Ok(false);
            }
            Command::NewWindow => {
                self.wins.push(Win::new(
                    target,
                    &mut self.engine,
                    SavedWindow::default(),
                    vec![SavedTab::default()],
                    &[],
                )?);
                return Ok(false);
            }
            Command::NewTab => {
                win.add(SavedTab::default());
                // Opening a blank tab never changes existing pages. Update
                // badges and focus in one notification, even with many tabs.
                win.place(true);
                if win.ready {
                    win.set_title();
                    win.send(json!({
                        "type":"created", "tab":win.tabs[win.active].summary(),
                        "plugins":self.plugins.views(win.tabs.len())
                    }));
                }
                return Ok(false);
            }
            Command::Preferences { section } => {
                if let Some(at) = win.tabs.iter().position(|t| t.preferences.is_some()) {
                    win.active = at;
                    if section.is_some() {
                        win.tabs[at].preferences = section;
                    }
                } else {
                    win.add(SavedTab::preferences(section.unwrap_or_default()));
                }
                focus = true;
            }
            Command::Activate { id } => {
                let Some(at) = win.tabs.iter().position(|t| t.id == id) else {
                    return Ok(false);
                };
                win.active = at;
                selection_only = existing_tab;
                focus = true;
            }
            Command::CloseTab { id } => {
                let Some(at) = win.tabs.iter().position(|t| t.id == id) else {
                    return Ok(false);
                };
                win.remove(at);
                if win.tabs.is_empty() {
                    win.add(SavedTab::default());
                    return Ok(self.close(index));
                }
                focus = true;
            }
            Command::CloseWindow => return Ok(self.close(index)),
            Command::Navigate { input } => {
                let (url, searching) = ipc::resolve_input(&input, self.search.engine)
                    .context("Проверьте адрес. Поддерживаются HTTP и HTTPS без логина и пароля.")?;
                if searching && !self.library.private {
                    if self.library.search(&input).is_err() {
                        win.notice("Не удалось сохранить запрос");
                    }
                    win.send(self.library.status());
                }
                let tab = &mut win.tabs[win.active];
                if let Some(page) = &tab.view {
                    page.load_url(&url)?;
                    tab.loading = true;
                }
                tab.preferences = None;
                tab.url = url;
                tab.title.clear();
                focus = true;
            }
            Command::Back | Command::Forward | Command::Reload | Command::Stop => {
                let tab = &mut win.tabs[win.active];
                if let Some(page) = &tab.view {
                    match cmd {
                        Command::Back => page.go_back()?,
                        Command::Forward => page.go_forward()?,
                        Command::Reload => page.reload()?,
                        _ => {
                            // SAFETY: вызов внутри UI-потока, вкладка жива.
                            unsafe { page.webview().Stop()? };
                            tab.loading = false;
                        }
                    }
                }
                focus = true;
            }
            Command::FocusAddress => {
                win.focus_address();
                return Ok(false);
            }
            Command::Minimize => {
                win.window.set_minimized(true);
                return Ok(false);
            }
            Command::Maximize => win.window.set_maximized(!win.window.is_maximized()),
            Command::Drag => {
                let _ = win.window.drag_window();
                return Ok(false);
            }
            Command::Appearance { layout, theme } => {
                self.layout = layout;
                self.theme = theme;
                all = true;
            }
            Command::SearchEngine { engine } => {
                self.search.engine = engine;
                all = true;
            }
            Command::SearchStyle { style } => {
                self.search.style = style;
                all = true;
            }
            Command::Plugin { request } => {
                let result = self.plugins.apply(request, win.tabs.len());
                // Only state-changing requests return Ok(None); invoke returns
                // the command text and cannot alter loaded plugins.
                refresh_page_css = matches!(result, Ok(None));
                notice = match result {
                    // Always distinguish manifest text from host diagnostics.
                    Ok(text) => text.map(|body| format!("Плагин · {body}")),
                    Err(e) => Some(e),
                };
                all = true;
            }
        }
        if focus
            && let Err(err) = win.open(
                win.active,
                &mut self.engine,
                &self.plugins,
                self.library.private,
            )
        {
            win.notice(&format!("{err:#}"));
        }
        win.place(focus);
        if selection_only {
            win.set_title();
            win.send(json!({"type":"selected","tab":win.tabs[win.active].summary()}));
        } else if all {
            for other in &self.wins {
                other.snapshot(self.layout, self.theme, self.search, &self.plugins);
            }
        } else {
            win.snapshot(self.layout, self.theme, self.search, &self.plugins);
        }
        if let Some(text) = notice {
            self.wins[index].notice(&text);
        }
        if refresh_page_css {
            // Plugin enable/disable/unload/remove changes page CSS for every
            // already loaded tab, including tabs opened before installation.
            // Dropping the old subscription removes its sheet; the new one
            // applies the current registry snapshot to the live document.
            let snapshot = (!self.library.private)
                .then(|| self.plugins.page_css())
                .filter(|snapshot| !snapshot.is_empty());
            for other in &mut self.wins {
                for tab in &mut other.tabs {
                    tab.page_css = None;
                    tab.page_css = snapshot.as_ref().and_then(|snapshot| {
                        tab.view.as_ref().and_then(|view| {
                            crate::plugins::page_css::attach(view, snapshot.clone())
                        })
                    });
                }
            }
        }
        Ok(false)
    }

    fn close(&mut self, index: usize) -> bool {
        if self.wins.len() == 1 {
            // Держим живым до последнего сохранения в основном цикле.
            return true;
        }
        self.wins.remove(index);
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_event_contains_exactly_one_tab() {
        // Same payload as a full state row, independent of the other tabs.
        for count in [10, 100] {
            let tabs: Vec<_> = (1..=count)
                .map(|id| {
                    Tab::new(
                        id,
                        SavedTab::new(&format!("https://example.org/page/{id}"), "Example"),
                    )
                })
                .collect();
            let all: Vec<_> = tabs.iter().map(Tab::summary).collect();
            let delta = tabs[0].change_message();
            assert_eq!(delta, json!({"type":"tab","tab":all[0]}));
            let list_bytes = serde_json::to_vec(&all).unwrap().len();
            let event_bytes = serde_json::to_vec(&delta).unwrap().len();
            assert!(event_bytes * (count as usize) < list_bytes * 2);
            println!("{count} tabs: list {list_bytes} B, event {event_bytes} B");
        }
    }
}
