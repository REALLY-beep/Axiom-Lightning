//! Hand-off is only attempted while another process holds the profile lock.
//! There is no listener thread, polling timer or text command interpreter.
use crate::{
    library::{identifier, valid_id},
    security,
    view::{Message, Proxy},
};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::{
    ffi::OsString, fs::File, io::Read, os::windows::ffi::OsStringExt, path::Path, sync::OnceLock,
};
use tao::{
    platform::windows::WindowExtWindows,
    window::{Window, WindowId},
};
use windows::Win32::{
    Foundation::{HANDLE, HWND, LPARAM, LRESULT, WPARAM},
    System::{
        DataExchange::COPYDATASTRUCT,
        Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW},
    },
    UI::{
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};
use windows_core::{BOOL, Owned, PWSTR, w};

const TAG: usize = 0x41314C47;
const MAX_PACKET: usize = 128 << 10;
const MAX_URLS: usize = 128;
const MARKER: windows_core::PCWSTR = w!("AxiomLightning.Browser.1");

pub fn launch_key() -> Result<&'static str> {
    static KEY: OnceLock<Option<String>> = OnceLock::new();
    KEY.get_or_init(|| identifier().ok())
        .as_deref()
        .context("Нет ключа окна")
}

// The marker is public. It distinguishes windows and rejects stale PIDs,
// but does not publish the full, per-launch capability from instance.json.
fn marker(key: &str) -> HANDLE {
    use sha2::{Digest, Sha256};
    let bytes = Sha256::digest(key);
    let value = u32::from_ne_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) | 1;
    HANDLE(value as usize as _)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Launch {
    key: String,
    urls: Vec<String>,
}
fn decode(bytes: &[u8], key: &str) -> Option<Vec<String>> {
    if bytes.len() > MAX_PACKET {
        return None;
    }
    let packet: Launch = serde_json::from_slice(bytes).ok()?;
    (packet.key == key
        && packet.urls.len() <= MAX_URLS
        && packet.urls.iter().all(|url| security::valid_url(url)))
    .then_some(packet.urls)
}

struct Receiver {
    proxy: Proxy,
    id: WindowId,
    key: &'static str,
}

unsafe extern "system" fn receive(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _: usize,
    data: usize,
) -> LRESULT {
    // Windows marshals WM_COPYDATA for the duration of the synchronous call.
    // Never retain its pointers or execute a command supplied by the sender.
    unsafe {
        let ptr = data as *mut Receiver;
        if msg == WM_COPYDATA {
            let Some(packet) = (lp.0 as *const COPYDATASTRUCT).as_ref() else {
                return LRESULT(0);
            };
            if packet.dwData != TAG
                || packet.lpData.is_null()
                || !(1..=MAX_PACKET).contains(&(packet.cbData as usize))
            {
                return LRESULT(0);
            }
            let bytes =
                std::slice::from_raw_parts(packet.lpData.cast::<u8>(), packet.cbData as usize);
            let recv = &*ptr;
            let Some(urls) = decode(bytes, recv.key) else {
                return LRESULT(0);
            };
            for url in urls {
                if recv
                    .proxy
                    .send_event((recv.id, Message::LaunchUrl(url)))
                    .is_err()
                {
                    return LRESULT(0);
                }
            }
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            } else if !IsWindowVisible(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_SHOW);
            }
            let _ = SetForegroundWindow(hwnd);
            return LRESULT(1);
        }
        if msg == WM_NCDESTROY {
            let _ = RemovePropW(hwnd, MARKER);
            let _ = RemoveWindowSubclass(hwnd, Some(receive), TAG);
            drop(Box::from_raw(ptr));
        }
        DefSubclassProc(hwnd, msg, wp, lp)
    }
}

pub fn receive_launches(window: &Window, proxy: Proxy) -> Result<()> {
    let hwnd = HWND(window.hwnd() as _);
    let key = launch_key()?;
    // The window owns the receiver until WM_NCDESTROY.
    unsafe {
        SetPropW(hwnd, MARKER, Some(marker(key)))?;
        let ptr = Box::into_raw(Box::new(Receiver {
            proxy,
            id: window.id(),
            key,
        }));
        if !SetWindowSubclass(hwnd, Some(receive), TAG, ptr as usize).as_bool() {
            drop(Box::from_raw(ptr));
            let _ = RemovePropW(hwnd, MARKER);
            anyhow::bail!("Не удалось настроить повторный запуск");
        }
    }
    Ok(())
}

#[derive(Deserialize)]
struct Instance {
    ready: bool,
    pid: u32,
    launch: String,
}
fn owner(root: &Path) -> Option<(Instance, Owned<HANDLE>)> {
    let mut bytes = Vec::new();
    File::open(root.join("instance.json"))
        .ok()?
        .take(1025)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > 1024 {
        return None;
    }
    let info: Instance = serde_json::from_slice(&bytes).ok()?;
    if !info.ready || !valid_id(&info.launch) || info.pid == std::process::id() {
        return None;
    }
    let mut name = vec![0u16; 32768];
    let mut len = name.len() as u32;
    // Pin the process and verify the image before releasing any URL text.
    let process = unsafe {
        let handle =
            Owned::new(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, info.pid).ok()?);
        QueryFullProcessImageNameW(
            *handle,
            Default::default(),
            PWSTR(name.as_mut_ptr()),
            &mut len,
        )
        .ok()?;
        handle
    };
    let path = OsString::from_wide(&name[..len as usize]);
    let exe = std::env::current_exe().ok()?;
    (std::fs::canonicalize(path).ok()? == std::fs::canonicalize(exe).ok()?)
        .then_some((info, process))
}

pub fn activate(root: &Path, urls: &[String]) -> Result<bool> {
    let Some((info, _process)) = owner(root) else {
        return Ok(false);
    };
    struct Target {
        pid: u32,
        marker: HANDLE,
        window: Option<HWND>,
    }
    unsafe extern "system" fn visit(hwnd: HWND, data: LPARAM) -> BOOL {
        unsafe {
            let state = &mut *(data.0 as *mut Target);
            let mut pid = 0;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == state.pid && GetPropW(hwnd, MARKER) == state.marker {
                let visible = IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool();
                if visible || state.window.is_none() {
                    state.window = Some(hwnd);
                }
                return BOOL::from(!visible);
            }
            BOOL(1)
        }
    }
    let mut target = Target {
        pid: info.pid,
        marker: marker(&info.launch),
        window: None,
    };
    // EnumWindows is synchronous. A hidden tray window is still eligible.
    unsafe {
        let _ = EnumWindows(Some(visit), LPARAM(&mut target as *mut _ as isize));
    }
    let Some(hwnd) = target.window else {
        return Ok(false);
    };
    let bytes = serde_json::to_vec(&serde_json::json!({"key":info.launch, "urls":urls}))?;
    ensure!(
        bytes.len() <= MAX_PACKET && urls.len() <= MAX_URLS,
        "Слишком много ссылок для передачи"
    );
    let packet = COPYDATASTRUCT {
        dwData: TAG,
        cbData: bytes.len() as u32,
        lpData: bytes.as_ptr().cast_mut().cast(),
    };
    let mut accepted = 0;
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid != target.pid || GetPropW(hwnd, MARKER) != target.marker {
            return Ok(false);
        }
        let _ = AllowSetForegroundWindow(pid);
        let sent = SendMessageTimeoutW(
            hwnd,
            WM_COPYDATA,
            WPARAM(0),
            LPARAM(&packet as *const _ as isize),
            SMTO_ABORTIFHUNG | SMTO_BLOCK | SMTO_ERRORONEXIT,
            4000,
            Some(&mut accepted),
        );
        if urls.is_empty() && (sent.0 == 0 || accepted != 1) {
            // An empty activation has no tab side effects. The owner may be
            // shutting down, so let the caller retry acquiring the profile lock.
            return Ok(false);
        }
        // After an uncertain URL handoff the receiver may already have queued
        // the links. Retrying that launch could duplicate tabs.
        ensure!(
            sent.0 != 0 && accepted == 1,
            "Другое окно Lightning не ответило на запрос"
        );
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == target.pid && GetPropW(hwnd, MARKER) == target.marker {
            let _ = SetForegroundWindow(hwnd);
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn protocol_only_accepts_this_launch_and_safe_urls() {
        let valid = br#"{"key":"test","urls":["https://example.org/","http://localhost/"]}"#;
        assert_eq!(decode(valid, "test").unwrap().len(), 2);
        assert!(decode(valid, "old").is_none());
        assert!(decode(br#"{"key":"test","urls":[],"cmd":"close_window"}"#, "test").is_none());
        for url in [
            "javascript:alert(1)",
            "file:///C:/a",
            "https://a:b@x/",
            "https://lightning.localhost/",
        ] {
            let raw = serde_json::json!({"key":"test", "urls":["https://example.org/", url]});
            assert!(decode(raw.to_string().as_bytes(), "test").is_none());
        }
        let too_many = vec!["https://example.org/"; MAX_URLS + 1];
        let raw = serde_json::json!({"key":"test", "urls":too_many});
        assert!(decode(raw.to_string().as_bytes(), "test").is_none());
        assert!(decode(&vec![b' '; MAX_PACKET + 1], "test").is_none());
    }
}
