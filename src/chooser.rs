//! Local bootstrap UI. No site context, session or profile library is opened
//! before the user chooses a profile. In particular, this is not a browser tab.
use crate::{
    ipc::Command,
    library::{self, Catalog, DEFAULT_ID, Selection},
    view::{self, Message},
};
use anyhow::{Context, Result};
use serde::Deserialize;
use serde_json::json;
use std::{borrow::Cow, path::Path};
use tao::{
    dpi::LogicalSize,
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoop},
    platform::{run_return::EventLoopExtRunReturn, windows::WindowBuilderExtWindows},
    window::{WindowBuilder, WindowId},
};
use wry::{
    WebContext, WebViewBuilderExtWindows,
    http::{Request, Response},
};

const PAGE: &str = "https://lightning.localhost/chooser.html";

fn serve(request: &Request<Vec<u8>>) -> Response<Cow<'static, [u8]>> {
    let (mime, bytes): (&str, &'static [u8]) = match (
        request.method().as_str(),
        request.uri().to_string().as_str(),
    ) {
        ("GET", "lightning://localhost/chooser.html") => (
            "text/html; charset=utf-8",
            include_bytes!("../ui/chooser.html"),
        ),
        ("GET", "lightning://localhost/chooser.css") => (
            "text/css; charset=utf-8",
            include_bytes!("../ui/chooser.css"),
        ),
        ("GET", "lightning://localhost/chooser.js") => (
            "text/javascript; charset=utf-8",
            include_bytes!("../ui/chooser.js"),
        ),
        _ => ("text/plain", b""),
    };
    Response::builder()
        .status(if bytes.is_empty() { 404 } else { 200 })
        .header("Content-Type", mime)
        .header("Content-Security-Policy", "default-src 'none'; script-src 'self'; style-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'")
        .header("X-Content-Type-Options", "nosniff")
        .header("Cache-Control", "no-store")
        .body(Cow::Borrowed(bytes))
        .expect("Статические HTTP-заголовки")
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum Action {
    Ready,
    Drag,
    Minimize,
    Close,
    Private,
    Open { id: String, ask: bool },
    Create { name: String, ask: bool },
}

pub fn choose(
    event_loop: &mut EventLoop<(WindowId, Message)>,
    base: &Path,
    mut names: Catalog,
    preferred: Option<String>,
    urls: &[String],
) -> Result<Option<Selection>> {
    let proxy = event_loop.create_proxy();
    let window = WindowBuilder::new()
        .with_title("Axiom Lightning · Выбор профиля")
        .with_inner_size(LogicalSize::new(856., 572.))
        .with_min_inner_size(LogicalSize::new(500., 390.))
        .with_decorations(false)
        .with_undecorated_shadow(true)
        .with_visible(false)
        .build(event_loop)?;
    if let Some(monitor) = window.current_monitor() {
        let size = monitor.size();
        let origin = monitor.position();
        let bounds = window.outer_size();
        window.set_outer_position(tao::dpi::PhysicalPosition::new(
            origin.x + (size.width.saturating_sub(bounds.width) / 2) as i32,
            origin.y + (size.height.saturating_sub(bounds.height) / 2) as i32,
        ));
    }
    let id = window.id();
    let mut ctx = WebContext::new(Some(base.join("chooser")));
    let ui = view::builder(&mut ctx)
        .with_profile_name("Chooser")
        .with_incognito(true)
        .with_https_scheme(true)
        .with_browser_accelerator_keys(false)
        .with_default_context_menus(false)
        .with_hotkeys_zoom(false)
        .with_background_color((24, 25, 27, 255))
        .with_custom_protocol("lightning".into(), |_, request| serve(&request))
        .with_url(PAGE)
        .with_navigation_handler(|url| url == PAGE)
        .with_download_started_handler(|_, _| false)
        .with_ipc_handler(move |request| {
            if request.uri() == PAGE && request.body().len() <= 1024 {
                let _ = proxy.send_event((
                    id,
                    Message::Shell(Command::Core {
                        action: "chooser".into(),
                        value: request.body().clone(),
                    }),
                ));
            }
        })
        .build_as_child(&window)
        .context("Не удалось открыть выбор профиля")?;
    view::resize_shell(&window, &ui);
    let mut selection = None;
    let mut private = false;
    let mut closing = false;
    let exit = event_loop.run_return(|event, _, flow| {
        if closing {
            return;
        }
        *flow = ControlFlow::Wait;
        let action = match event {
            Event::WindowEvent {
                window_id,
                event: WindowEvent::CloseRequested,
                ..
            } if window_id == id => Action::Close,
            Event::WindowEvent {
                window_id,
                event: WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. },
                ..
            } if window_id == id => {
                view::resize_shell(&window, &ui);
                return;
            }
            Event::UserEvent((win, Message::Shell(Command::Core { action, value })))
                if win == id && action == "chooser" =>
            {
                let Ok(action) = serde_json::from_str::<Action>(&value) else {
                    return;
                };
                action
            }
            _ => return,
        };
        let result: Result<bool> = (|| {
            let (chosen, ask) = match action {
                Action::Ready => {
                    let mut profiles = vec![json!({"id":DEFAULT_ID, "name":"Основной"})];
                    for (name, key) in &names {
                        if library::valid_id(key) {
                            profiles.push(json!({"id":key,"name":name}));
                        }
                    }
                    let model = json!({"profiles": profiles, "preferred":preferred});
                    ui.evaluate_script(&format!("window.chooser.render({model})"))?;
                    window.set_visible(true);
                    let _ = ui.focus();
                    return Ok(false);
                }
                Action::Drag => {
                    let _ = window.drag_window();
                    return Ok(false);
                }
                Action::Minimize => {
                    window.set_minimized(true);
                    return Ok(false);
                }
                Action::Close => return Ok(true),
                Action::Private => {
                    private = true;
                    return Ok(true);
                }
                Action::Open { id, ask } => (id, ask),
                Action::Create { name, ask } => {
                    let name = name.trim();
                    let key = library::create_profile(name)?;
                    names.insert(name.to_owned(), key.clone());
                    (key, ask)
                }
            };
            let selected = library::selected(base, &names, &chosen)?;
            let save = (!ask).then_some(chosen.as_str());
            if preferred.as_deref() != save {
                library::remember(base, save)?;
            }
            selection = Some(selected);
            Ok(true)
        })();
        match result {
            Ok(true) => {
                closing = true;
                window.set_visible(false);
                *flow = ControlFlow::Exit;
            }
            Ok(false) => (),
            Err(err) => {
                let message = json!(err.to_string());
                let _ = ui.evaluate_script(&format!("window.chooser.error({message})"));
            }
        }
    });
    anyhow::ensure!(exit == 0, "Выбор профиля завершился с ошибкой ({exit})");
    if private {
        std::process::Command::new(std::env::current_exe()?)
            .arg("--launch-private")
            .args(urls)
            .spawn()?;
    }
    Ok(selection)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn isolated_routes_and_commands() {
        for path in ["chooser.html", "chooser.css", "chooser.js"] {
            let request = Request::get(format!("lightning://localhost/{path}"))
                .body(vec![])
                .unwrap();
            assert_eq!(serve(&request).status(), 200);
        }
        for uri in [
            "lightning://localhost/index.html",
            "lightning://other/chooser.html",
            "lightning://localhost/chooser.js?q",
        ] {
            let request = Request::get(uri).body(vec![]).unwrap();
            assert_eq!(serve(&request).status(), 404);
        }
        assert!(
            serde_json::from_str::<Action>(
                r#"{"action":"open","id":"default","ask":true,"url":"https://test/"}"#
            )
            .is_err()
        );
        assert!(serde_json::from_str::<Action>(r#"{"action":"agent_config"}"#).is_err());
    }
}
