//! The loopback listener must not be a proxy for unrelated processes.
//! Check the peer tuple before accepting SOCKS and require WebView2 ancestry.
use anyhow::{Result, ensure};
use std::net::{Ipv4Addr, TcpStream};
use windows::Win32::{
    NetworkManagement::IpHelper::{
        GetExtendedTcpTable, MIB_TCPROW_OWNER_PID, TCP_TABLE_OWNER_PID_CONNECTIONS,
    },
    System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    },
};
use windows_core::Owned;

pub(super) fn belongs_to_webview(client: &TcpStream) -> Result<bool> {
    let peer = client.peer_addr()?;
    let local = client.local_addr()?;
    if peer.ip() != Ipv4Addr::LOCALHOST || local.ip() != Ipv4Addr::LOCALHOST {
        return Ok(false);
    }
    const AF_INET: u32 = 2;
    // SAFETY: Win32 writes at most 'size' bytes into a u32-aligned buffer.
    // Both the row count and the byte length are checked before indexing it.
    let mut size = 0;
    unsafe {
        GetExtendedTcpTable(
            None,
            &mut size,
            false,
            AF_INET,
            TCP_TABLE_OWNER_PID_CONNECTIONS,
            0,
        );
    }
    ensure!((4..=16_777_216).contains(&size), "Invalid peer table");
    let mut buf = vec![0u32; (size as usize).div_ceil(4) + 512];
    size = std::mem::size_of_val(&buf[..]) as u32;
    let status = unsafe {
        GetExtendedTcpTable(
            Some(buf.as_mut_ptr().cast()),
            &mut size,
            false,
            AF_INET,
            TCP_TABLE_OWNER_PID_CONNECTIONS,
            0,
        )
    };
    ensure!(
        status == 0
            && buf[0] as usize
                <= std::mem::size_of_val(&buf[1..]) / size_of::<MIB_TCPROW_OWNER_PID>(),
        "Peer unavailable"
    );
    let rows = unsafe {
        std::slice::from_raw_parts(
            buf[1..].as_ptr().cast::<MIB_TCPROW_OWNER_PID>(),
            buf[0] as usize,
        )
    };
    let Some(row) = rows.iter().find(|entry| {
        entry.dwLocalAddr.to_ne_bytes() == Ipv4Addr::LOCALHOST.octets()
            && entry.dwRemoteAddr.to_ne_bytes() == Ipv4Addr::LOCALHOST.octets()
            && u16::from_be(entry.dwLocalPort as u16) == peer.port()
            && u16::from_be(entry.dwRemotePort as u16) == local.port()
    }) else {
        return Ok(false);
    };
    let mut pid = row.dwOwningPid;
    let mut info = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    // SAFETY: the snapshot remains owned for all iterations; dwSize is set.
    unsafe {
        let snapshot = Owned::new(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)?);
        for _ in 0..5 {
            Process32FirstW(*snapshot, &mut info)?;
            while info.th32ProcessID != pid {
                Process32NextW(*snapshot, &mut info)?;
            }
            let path = info.szExeFile.split(|c| *c == 0).next().unwrap_or_default();
            if !String::from_utf16_lossy(path).eq_ignore_ascii_case("msedgewebview2.exe") {
                return Ok(false);
            }
            pid = info.th32ParentProcessID;
            if pid == std::process::id() {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_a_non_webview_client() {
        let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let _connection = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let client = listener.accept().unwrap().0;
        assert!(!belongs_to_webview(&client).unwrap_or(false));
    }
}
