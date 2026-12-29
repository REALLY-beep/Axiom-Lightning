//! Windows integration shared by normal browser windows and site shortcuts.
use anyhow::{Context, Result, ensure};
use std::path::PathBuf;
use tao::{
    event::Event,
    event_loop::{ControlFlow, EventLoop},
    platform::windows::WindowExtWindows,
    window::{Window, WindowBuilder},
};
use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile},
    UI::{Shell::*, WindowsAndMessaging::*},
};
use windows_core::{BOOL, GUID, HSTRING, Interface, w};
use wry::WebContext;

fn known(id: &GUID) -> Result<PathBuf> {
    let raw = unsafe { SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None)? };
    Ok(PathBuf::from(webview2_com::take_pwstr(raw)))
}
pub fn test_downloads() -> Option<PathBuf> {
    let root = PathBuf::from(std::env::var_os("LIGHTNING_PROFILE")?);
    let path = PathBuf::from(std::env::var_os("LIGHTNING_TEST_DOWNLOADS")?);
    (path.is_absolute() && path.starts_with(root.parent()?) && path.is_dir()).then_some(path)
}
pub fn downloads() -> Result<PathBuf> {
    if let Some(path) = test_downloads() {
        return Ok(path);
    }
    known(&FOLDERID_Downloads)
}
pub fn open_downloads() -> Result<()> {
    let folder = downloads()?;
    std::fs::create_dir_all(&folder)?;
    std::process::Command::new("explorer.exe")
        .arg(folder)
        .spawn()?;
    Ok(())
}

const TRAY: u32 = WM_APP + 348;
struct Tray {
    data: NOTIFYICONDATAW,
    hidden: bool,
    restart: u32,
}
const HIDE_AFTER_MINIMIZE: u32 = TRAY + 1;
unsafe extern "system" fn on_window(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _: usize,
    data: usize,
) -> LRESULT {
    // SetWindowSubclass owns exactly one reference until WM_NCDESTROY.
    unsafe {
        let ptr = data as *mut Tray;
        if msg == WM_SIZE && wp.0 == SIZE_MINIMIZED as usize && !(*ptr).hidden {
            let _ = PostMessageW(Some(hwnd), HIDE_AFTER_MINIMIZE, WPARAM(0), LPARAM(0));
        } else if msg == HIDE_AFTER_MINIMIZE && IsIconic(hwnd).as_bool() && !(*ptr).hidden {
            if Shell_NotifyIconW(NIM_ADD, &(*ptr).data).as_bool() {
                (*ptr).hidden = true;
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
        } else if (msg == TRAY
            && matches!(lp.0 as u32, WM_LBUTTONUP | WM_RBUTTONUP | WM_LBUTTONDBLCLK))
            || (msg == (*ptr).restart && msg != 0 && (*ptr).hidden)
        {
            (*ptr).hidden = false;
            let _ = Shell_NotifyIconW(NIM_DELETE, &(*ptr).data);
            let _ = ShowWindow(hwnd, SW_RESTORE);
            let _ = SetForegroundWindow(hwnd);
            return LRESULT(0);
        } else if msg == WM_SIZE && wp.0 != SIZE_MINIMIZED as usize && (*ptr).hidden {
            let _ = Shell_NotifyIconW(NIM_DELETE, &(*ptr).data);
            (*ptr).hidden = false;
        } else if msg == WM_NCDESTROY {
            let _ = RemoveWindowSubclass(hwnd, Some(on_window), 73);
            let tray = Box::from_raw(ptr);
            let _ = Shell_NotifyIconW(NIM_DELETE, &tray.data);
            let _ = DestroyIcon(tray.data.hIcon);
        }
        DefSubclassProc(hwnd, msg, wp, lp)
    }
}
pub fn tray(window: &Window, title: &str) -> Result<()> {
    let hwnd = HWND(window.hwnd() as _);
    let exe = std::env::current_exe()?;
    unsafe {
        let icon = ExtractIconW(None, &HSTRING::from(exe.as_os_str()), 0);
        ensure!(icon.0 as usize > 1, "Нет значка приложения");
        let mut data = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as _,
            hWnd: hwnd,
            uID: 73,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: TRAY,
            hIcon: icon,
            ..Default::default()
        };
        for (slot, code) in data.szTip.iter_mut().take(126).zip(title.encode_utf16()) {
            *slot = code;
        }
        let route = Box::into_raw(Box::new(Tray {
            data,
            hidden: false,
            restart: RegisterWindowMessageW(w!("TaskbarCreated")),
        }));
        if !SetWindowSubclass(hwnd, Some(on_window), 73, route as usize).as_bool() {
            drop(Box::from_raw(route));
            let _ = DestroyIcon(icon);
            anyhow::bail!("Трей недоступен")
        }
        for size in [ICON_SMALL, ICON_BIG] {
            let _ = SendMessageW(
                hwnd,
                WM_SETICON,
                Some(WPARAM(size as usize)),
                Some(LPARAM(icon.0 as isize)),
            );
        }
    }
    Ok(())
}
pub fn activate(pid: u32) -> bool {
    unsafe extern "system" fn visit(hwnd: HWND, data: LPARAM) -> BOOL {
        unsafe {
            let state = &mut *(data.0 as *mut (u32, bool));
            let mut owner = 0;
            GetWindowThreadProcessId(hwnd, Some(&mut owner));
            if owner == state.0 {
                let mut title = [0u16; 128];
                let len = GetWindowTextW(hwnd, &mut title).max(0) as usize;
                if String::from_utf16_lossy(&title[..len]).starts_with("Axiom Lightning") {
                    state.1 = true;
                    let _ = ShowWindow(hwnd, SW_RESTORE);
                    let _ = SetForegroundWindow(hwnd);
                    return BOOL(0);
                }
            }
            BOOL(1)
        }
    }
    let mut state = (pid, false);
    unsafe {
        let _ = EnumWindows(Some(visit), LPARAM(&mut state as *mut _ as isize));
    }
    state.1
}

fn app_dir() -> Result<PathBuf> {
    Ok(crate::profile::Profile::location()?.join("apps"))
}
fn site_id(site: &str) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(site.as_bytes()))[..32].to_owned()
}
pub fn install_site(raw: &str) -> Result<()> {
    let mut site = url::Url::parse(raw)?;
    ensure!(
        crate::security::valid_url(raw)
            && (site.scheme() == "https"
                || matches!(site.host_str(), Some("127.0.0.1" | "localhost"))),
        "Для приложения нужен HTTPS"
    );
    site.set_query(None);
    site.set_fragment(None);
    let id = site_id(site.as_str());
    let host = site.host_str().context("Не указан домен")?;
    let folder = app_dir()?;
    std::fs::create_dir_all(&folder)?;
    let label: String = host
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'))
        .take(72)
        .collect();
    let desktop = if std::env::var_os("LIGHTNING_TEST_DESKTOP").is_some() {
        test_downloads().context("Нет тестового каталога ярлыков")?
    } else {
        known(&FOLDERID_Desktop)?
    };
    let path = desktop.join(format!("Lightning · {label} - {}.lnk", &id[..6]));
    ensure!(!path.exists(), "Ярлык уже есть на рабочем столе");
    let exe = HSTRING::from(std::env::current_exe()?.as_os_str());
    crate::profile::write_json(&folder.join(format!("{id}.json")), &site.as_str())?;
    // Never forward untrusted URL text as shell arguments.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&exe)?;
        link.SetArguments(&HSTRING::from(format!("--app {id}")))?;
        link.SetIconLocation(&exe, 0)?;
        link.SetDescription(&HSTRING::from(site.as_str()))?;
        link.cast::<IPersistFile>()?
            .Save(&HSTRING::from(path.as_os_str()), true)?;
    }
    Ok(())
}
pub fn run_site(id: &str) -> Result<()> {
    ensure!(crate::library::valid_id(id), "Неизвестное приложение");
    let root = app_dir()?;
    let raw: String = serde_json::from_slice(&std::fs::read(root.join(format!("{id}.json")))?)?;
    ensure!(
        site_id(&raw) == id && crate::security::valid_url(&raw),
        "Некорректная ссылка"
    );
    let origin = url::Url::parse(&raw)?.origin();
    let event_loop = EventLoop::new();
    let window = WindowBuilder::new()
        .with_title(format!("Lightning · {}", origin.ascii_serialization()))
        .build(&event_loop)?;
    let _ = tray(&window, "Lightning · Приложение");
    let mut ctx = WebContext::new(Some(root.join(id)));
    let view = crate::view::builder(&mut ctx)
        .with_navigation_handler(move |s| {
            crate::security::valid_url(&s)
                && url::Url::parse(&s).is_ok_and(|u| u.origin() == origin)
        })
        .build(&window)?;
    crate::security::install(&view)?;
    view.load_url(&raw)?;
    event_loop.run(move |event, _, flow| {
        let _ = (&view, &window, &ctx);
        *flow = if matches!(
            event,
            Event::WindowEvent {
                event: tao::event::WindowEvent::CloseRequested,
                ..
            }
        ) {
            ControlFlow::Exit
        } else {
            ControlFlow::Wait
        };
    })
}
