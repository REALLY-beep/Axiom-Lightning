//! Only A questions to a literal Cloudflare IP. WinHTTP checks TLS, does not
//! follow redirects, send credentials, use a system proxy or use site cookies.
use anyhow::{Result, ensure};
use serde::Deserialize;
use std::{ffi::c_void, net::Ipv4Addr, ptr};
use windows::Win32::Networking::WinHttp::*;
use windows_core::{HSTRING, PCWSTR, w};

struct Handle(*mut c_void);
impl Handle {
    fn new(ptr: *mut c_void) -> Result<Self> {
        if ptr.is_null() {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(Self(ptr))
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: each handle has a single owner and is non-null.
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

fn valid_domain(host: &str) -> bool {
    host.len() <= 253
        && host.contains('.')
        && ![
            ".localhost",
            ".local",
            ".home.arpa",
            ".internal",
            ".lan",
            ".onion",
            ".corp",
            ".test",
            ".invalid",
        ]
        .iter()
        .any(|suffix| host.ends_with(suffix))
        && host.split('.').all(|s| {
            !s.is_empty()
                && s.len() <= 63
                && !s.starts_with('-')
                && !s.ends_with('-')
                && s.bytes().all(|ch| ch.is_ascii_alphanumeric() || ch == b'-')
        })
}

#[derive(Deserialize)]
struct Reply {
    #[serde(rename = "Status")]
    status: u16,
    #[serde(default, rename = "Answer")]
    answer: Vec<Record>,
}
#[derive(Deserialize)]
struct Record {
    #[serde(rename = "type")]
    kind: u16,
    data: String,
}

fn parse(data: &[u8]) -> Result<Vec<Ipv4Addr>> {
    let reply: Reply = serde_json::from_slice(data)?;
    ensure!(reply.status == 0, "Unresolved domain");
    Ok(reply
        .answer
        .into_iter()
        .filter(|record| record.kind == 1)
        .filter_map(|r| r.data.parse().ok())
        .collect())
}

pub(super) fn resolve(name: &str) -> Result<Vec<Ipv4Addr>> {
    let host = name.trim_end_matches('.').to_ascii_lowercase();
    ensure!(valid_domain(&host), "Invalid or local name");
    let path = HSTRING::from(format!("/dns-query?name={host}&type=A"));
    let accept: Vec<_> = "Accept: application/dns-json\r\n".encode_utf16().collect();
    // SAFETY: blocking calls run on a dedicated connection thread. All pointers
    // and buffers remain valid through return, handles drop in reverse order.
    unsafe {
        let session = Handle::new(WinHttpOpen(
            w!("Axiom-Lightning"),
            WINHTTP_ACCESS_TYPE_NO_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ))?;
        WinHttpSetTimeouts(session.0, 4000, 4000, 5000, 5000)?;
        let endpoint = Handle::new(WinHttpConnect(session.0, w!("1.1.1.1"), 443, 0))?;
        let req = Handle::new(WinHttpOpenRequest(
            endpoint.0,
            w!("GET"),
            &path,
            PCWSTR::null(),
            PCWSTR::null(),
            ptr::null(),
            WINHTTP_FLAG_SECURE | WINHTTP_FLAG_REFRESH,
        ))?;
        let disabled =
            WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_REDIRECTS | WINHTTP_DISABLE_AUTHENTICATION;
        WinHttpSetOption(
            Some(req.0),
            WINHTTP_OPTION_DISABLE_FEATURE,
            Some(&disabled.to_ne_bytes()),
        )?;
        WinHttpSendRequest(req.0, Some(&accept), None, 0, 0, 0)?;
        WinHttpReceiveResponse(req.0, ptr::null_mut())?;
        let mut status = 0u32;
        let mut len = size_of::<u32>() as u32;
        WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(ptr::addr_of_mut!(status).cast()),
            &mut len,
            ptr::null_mut(),
        )?;
        ensure!(status == 200, "DNS response error");
        let mut data = Vec::new();
        let mut buffer = [0u8; 4096];
        loop {
            let mut n = 0u32;
            WinHttpReadData(
                req.0,
                buffer.as_mut_ptr().cast(),
                buffer.len() as u32,
                &mut n,
            )?;
            if n == 0 {
                break;
            }
            ensure!(data.len() + n as usize <= 65536, "Oversized answer");
            data.extend_from_slice(&buffer[..n as usize]);
        }
        parse(&data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_local_names_and_query_injection() {
        assert!(valid_domain("www.example.org"));
        for s in [
            "localhost",
            "host.lan",
            "internal.local",
            "host.home.arpa",
            "a.b&type=MX",
            "a.b/",
            "a..b",
        ] {
            assert!(!valid_domain(s));
        }
    }
    #[test]
    fn parse_only_valid_a_records() {
        let sample=br#"{"Status":0,"Answer":[{"type":5,"data":"alias.example."},{"type":1,"data":"1.1.1.1"}]}"#;
        assert_eq!(parse(sample).unwrap(), vec![Ipv4Addr::new(1, 1, 1, 1)]);
        assert!(parse(br#"{"Status":3}"#).is_err());
    }
    #[test]
    #[ignore = "Requires a direct HTTPS connection to Cloudflare"]
    fn cloudflare_integration() {
        assert!(!resolve("example.org").unwrap().is_empty());
    }
}
