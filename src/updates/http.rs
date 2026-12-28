//! Synchronous WinHTTP on a dedicated worker. No WebView cookies or profile.
use anyhow::{Result, ensure};
use std::{
    ffi::c_void,
    ptr,
    time::{Duration, Instant},
};
use windows::Win32::Networking::WinHttp::*;
use windows_core::{HSTRING, PCWSTR, w};

struct Handle(*mut c_void);
impl Handle {
    fn new(raw: *mut c_void) -> Result<Self> {
        if raw.is_null() {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(Self(raw))
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: only non-null WinHTTP handles are wrapped, each exactly once.
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

pub(super) fn get(path: &str, limit: usize, api: bool) -> Result<Option<Vec<u8>>> {
    let host = if api {
        w!("api.github.com")
    } else {
        w!("github.com")
    };
    let path = HSTRING::from(path);
    let started = Instant::now();
    // SAFETY: calls are synchronous, child handles are dropped first, buffers
    // remain borrowed until each API returns. TLS verification stays enabled.
    unsafe {
        let session = Handle::new(WinHttpOpen(
            w!("Axiom-Lightning"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ))?;
        WinHttpSetTimeouts(session.0, 5000, 5000, 8000, 10000)?;
        let connection = Handle::new(WinHttpConnect(session.0, host, 443, 0))?;
        let request = Handle::new(WinHttpOpenRequest(
            connection.0,
            w!("GET"),
            &path,
            PCWSTR::null(),
            PCWSTR::null(),
            ptr::null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        let disabled = WINHTTP_DISABLE_COOKIES
            | WINHTTP_DISABLE_AUTHENTICATION
            | if api { WINHTTP_DISABLE_REDIRECTS } else { 0 };
        WinHttpSetOption(
            Some(request.0),
            WINHTTP_OPTION_DISABLE_FEATURE,
            Some(&disabled.to_ne_bytes()),
        )?;
        WinHttpSetOption(
            Some(request.0),
            WINHTTP_OPTION_REDIRECT_POLICY,
            Some(&WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP.to_ne_bytes()),
        )?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0)?;
        WinHttpReceiveResponse(request.0, ptr::null_mut())?;
        let mut status = 0u32;
        let mut len = size_of::<u32>() as u32;
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(ptr::addr_of_mut!(status).cast()),
            &mut len,
            ptr::null_mut(),
        )?;
        if api && status == 404 {
            return Ok(None);
        }
        ensure!(status == 200, "GitHub HTTP {status}");
        let mut out = Vec::new();
        let mut chunk = [0u8; 32768];
        loop {
            ensure!(started.elapsed() < Duration::from_secs(90), "Тайм-аут");
            let mut read = 0;
            WinHttpReadData(
                request.0,
                chunk.as_mut_ptr().cast(),
                chunk.len() as u32,
                &mut read,
            )?;
            if read == 0 {
                break;
            }
            ensure!(out.len() + read as usize <= limit, "Превышен размер ответа");
            out.extend_from_slice(&chunk[..read as usize]);
        }
        Ok(Some(out))
    }
}
