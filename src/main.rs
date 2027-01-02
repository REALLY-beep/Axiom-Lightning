//! Axiom Lightning. На основе Axiom 0.8.5, MIT, см. LICENSE.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod agent;
mod browser;
mod chooser;
mod desktop;
mod favicon;
mod ipc;
mod library;
mod overlay;
mod plugins;
mod profile;
mod security;
mod theme;
#[cfg(feature = "network-monitor")]
mod traffic;
mod updates;
mod view;

use anyhow::Result;
use std::time::{Duration, Instant};
use tao::{
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder},
};

use crate::{browser::Browser, ipc::Command, profile::Profile, view::Message};

fn main() {
    if let Some(result) = agent::entry() {
        if let Err(error) = result {
            eprintln!("{error:#}");
            std::process::exit(1);
        }
        return;
    }
    if let Err(error) = run() {
        let message = format!("{error:#}");
        eprintln!("{message}");
        use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
        use windows_core::HSTRING;
        // SAFETY: строки живы до возврата синхронного диалога.
        unsafe {
            let _ = MessageBoxW(
                None,
                &HSTRING::from(message),
                &HSTRING::from("Axiom Lightning"),
                MB_ICONERROR | MB_OK,
            );
        }
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    if updates::install::run_if_helper()? {
        return Ok(());
    }
    let health_profile = updates::install::health_profile_requested()?;
    let health = health_profile.is_some();
    if !health {
        updates::install::recover_startup()?;
        if library::special_launch()? {
            return Ok(());
        }
    }
    let urls: Vec<_> = std::env::args_os()
        .skip(1)
        .filter_map(|s| s.into_string().ok())
        .filter(|s| security::valid_url(s))
        .collect();
    let mut event_loop = EventLoopBuilder::with_user_event().build();
    let selection = if let Some(path) = health_profile {
        (path, "Проверка обновления".to_owned(), false)
    } else {
        let Some(selection) = library::selection(&mut event_loop, &urls)? else {
            return Ok(());
        };
        selection
    };
    let Some(profile) = Profile::resolve(selection, &urls)? else {
        return Ok(());
    };
    let session = profile.load()?;
    let mut browser = Browser::new(
        &event_loop,
        event_loop.create_proxy(),
        &profile,
        session,
        &urls,
    )?;
    let mut ready = false;
    let mut next_save = None;
    let mut closing = false;
    event_loop.run(move |event, target, flow| {
        if closing {
            return;
        }
        let mut exit = false;
        let input = match event {
            Event::UserEvent(payload) => Some(payload),
            Event::WindowEvent {
                window_id,
                event: WindowEvent::CloseRequested,
                ..
            } => Some((window_id, Message::Shell(Command::CloseWindow))),
            Event::WindowEvent {
                window_id,
                event: WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. },
                ..
            } => {
                browser.resize(window_id);
                None
            }
            // При завершении сеанса Windows событие CloseRequested не гарантировано.
            Event::LoopDestroyed => {
                exit = true;
                None
            }
            _ => None,
        };
        if let Some((id, msg)) = input {
            let changed = !matches!(
                msg,
                Message::Shell(
                    Command::Layout { .. }
                        | Command::AgentStatus
                        | Command::AiStatus
                        | Command::AiTab { .. }
                        | Command::Core { .. }
                        | Command::Drag
                        | Command::Minimize
                        | Command::Plugin { .. }
                ) | Message::Ai(_)
                    | Message::Download(..)
                    | Message::Favicon(..)
                    | Message::Notice(_)
                    | Message::DismissPopup
            );
            let handled = if matches!(msg, Message::Shell(Command::InstallUpdate)) {
                browser.install_update(id, &profile)
            } else {
                browser.dispatch(target, id, msg)
            };
            match handled {
                Ok(quit) => exit = quit,
                Err(err) => {
                    if let Some(win) = browser.by_id(id) {
                        win.notice(&format!("{err:#}"));
                    }
                }
            }
            if changed && next_save.is_none() {
                next_save = Some(Instant::now() + Duration::from_secs(2));
            }
            if !ready && browser.ready() {
                if let Err(err) = profile.ready() {
                    eprintln!("{err}");
                }
                ready = true;
                // A candidate must actually initialize WebView2 in the
                // disposable profile before the portable transaction commits.
                if health {
                    if let Err(err) = updates::install::mark_health_ready(&profile.root) {
                        eprintln!("{err}");
                    }
                    exit = true;
                }
            }
        }
        if !exit && ready && browser.updater.automatic_in() == Some(0) {
            browser.check_updates();
            next_save = Some(Instant::now());
        }
        if exit || next_save.is_some_and(|deadline| Instant::now() >= deadline) {
            if let Err(err) = profile.save(&browser.session()) {
                eprintln!("Не удалось сохранить сессию: {err}");
                browser.warn_save();
            }
            next_save = None;
        }
        if exit {
            closing = true;
            profile.clear_ready();
            *flow = ControlFlow::Exit;
        } else {
            let wake = browser
                .updater
                .automatic_in()
                .filter(|_| ready)
                .map(|secs| Instant::now() + Duration::from_secs(secs.min(3600)));
            #[cfg(feature = "network-monitor")]
            let wake = wake
                .into_iter()
                .chain(browser.network_tick(Instant::now()))
                .min();
            *flow = next_save
                .into_iter()
                .chain(wake)
                .min()
                .map_or(ControlFlow::Wait, ControlFlow::WaitUntil);
        }
    });
}
