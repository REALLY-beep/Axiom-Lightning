//! Optional WebView2 DNS transport. Chromium SOCKS5 sends the host name to
//! the endpoint. Only this browser's WebView2 descendants may ask it to make
//! outbound web connections. No system proxy changes, TLS interception or
//! fallback to the machine resolver.
mod doh;
mod peer;

use anyhow::{Result, bail, ensure};
use std::{
    io::{self, Read, Write},
    net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream},
    sync::{
        OnceLock,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
    time::Duration,
};

const TIMEOUT: Duration = Duration::from_secs(8);
const LIMIT: usize = 64;
static CONFIG: OnceLock<String> = OnceLock::new();
static SESSIONS: AtomicUsize = AtomicUsize::new(0);

pub fn browser_args(enabled: bool) -> &'static str {
    if !enabled {
        return "";
    }
    CONFIG.get_or_init(|| match start() {
        Ok(port) => format!(
            r#"--proxy-server=socks5://127.0.0.1:{port} --host-resolver-rules="MAP * ~NOTFOUND, EXCLUDE 127.0.0.1""#
        ),
        Err(_) => {
            use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
            use windows_core::w;
            // A failed start must not silently leak names to the OS resolver.
            unsafe {
                let _ = MessageBoxW(
                    None,
                    w!("Не удалось запустить защищённый DNS. Чтобы восстановить доступ к сайтам, выключите 1.1.1.1 в плагинах и перезапустите Lightning."),
                    w!("Lightning · 1.1.1.1"),
                    MB_OK | MB_ICONERROR,
                );
            }
            r#"--host-resolver-rules="MAP * ~NOTFOUND""#.to_owned()
        }
    })
}

struct Session;
impl Drop for Session {
    fn drop(&mut self) {
        SESSIONS.fetch_sub(1, Ordering::Relaxed);
    }
}

fn start() -> Result<u16> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let port = listener.local_addr()?.port();
    thread::Builder::new()
        .name("lightning-doh".into())
        .spawn(move || {
            for incoming in listener.incoming() {
                let Ok(client) = incoming else {
                    thread::sleep(Duration::from_millis(50));
                    continue;
                };
                if SESSIONS
                    .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                        (n < LIMIT).then_some(n + 1)
                    })
                    .is_err()
                {
                    continue;
                }
                let session = Session;
                let _ = thread::Builder::new()
                    .name("lightning-web".into())
                    .spawn(move || {
                        let _session = session;
                        let _ = serve(client);
                    });
            }
        })?;
    Ok(port)
}

fn serve(mut client: TcpStream) -> Result<()> {
    client.set_read_timeout(Some(TIMEOUT))?;
    client.set_write_timeout(Some(TIMEOUT))?;
    ensure!(peer::belongs_to_webview(&client)?, "Wrong owner");
    let greeting = read::<2>(&mut client)?;
    ensure!(greeting[0] == 5 && greeting[1] > 0, "Expected SOCKS5");
    let mut methods = [0; 255];
    let offered = &mut methods[..greeting[1] as usize];
    client.read_exact(offered)?;
    ensure!(offered.contains(&0), "Unsupported authentication");
    client.write_all(&[5, 0])?;
    let target = destination(&mut client).and_then(|(ips, port)| {
        for ip in ips.into_iter().take(3) {
            if let Ok(stream) = TcpStream::connect_timeout(&SocketAddr::from((ip, port)), TIMEOUT) {
                return Ok(stream);
            }
        }
        bail!("Connection refused")
    });
    let Ok(mut remote) = target else {
        client.write_all(&[5, 4, 0, 1, 0, 0, 0, 0, 0, 0])?;
        return Ok(());
    };
    remote.set_nodelay(true)?;
    client.set_nodelay(true)?;
    let idle = Some(Duration::from_secs(180));
    for socket in [&remote, &client] {
        socket.set_read_timeout(idle)?;
        socket.set_write_timeout(idle)?;
    }
    client.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0])?;
    let (mut request, mut upstream) = (client.try_clone()?, remote.try_clone()?);
    let relay = thread::Builder::new()
        .name("lightning-upload".into())
        .spawn(move || {
            let _ = io::copy(&mut request, &mut upstream);
            let _ = upstream.shutdown(Shutdown::Write);
        })?;
    let _ = io::copy(&mut remote, &mut client);
    let _ = client.shutdown(Shutdown::Both);
    let _ = remote.shutdown(Shutdown::Both);
    let _ = relay.join();
    Ok(())
}

fn read<const N: usize>(source: &mut impl Read) -> io::Result<[u8; N]> {
    let mut bytes = [0; N];
    source.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn destination(source: &mut impl Read) -> Result<(Vec<Ipv4Addr>, u16)> {
    let [5, 1, 0, kind] = read::<4>(source)? else {
        bail!("Unsupported request")
    };
    let name = match kind {
        1 => Ipv4Addr::from(read::<4>(source)?).to_string(),
        3 => {
            let n = read::<1>(source)?[0] as usize;
            let mut bytes = vec![0; n];
            source.read_exact(&mut bytes)?;
            String::from_utf8(bytes)?
        }
        _ => bail!("IPv4 and domain names only"),
    };
    let port = u16::from_be_bytes(read::<2>(source)?);
    ensure!(matches!(port, 80 | 443), "Web ports only");
    let ips = if let Ok(addr) = name.parse::<Ipv4Addr>() {
        vec![addr]
    } else {
        doh::resolve(&name)?
    };
    ensure!(
        !ips.is_empty() && ips.iter().copied().all(public),
        "Public IPv4 only"
    );
    Ok((ips, port))
}

fn public(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    !ip.is_private()
        && !ip.is_loopback()
        && !ip.is_link_local()
        && !ip.is_documentation()
        && a != 0
        && a < 224
        && !(a == 100 && (64..=127).contains(&b))
        && !(a == 198 && matches!(b, 18 | 19))
        && !(a == 192 && matches!((b, c), (0, 0) | (88, 99)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn traffic_is_public_web_only() {
        for address in [
            [127, 0, 0, 1],
            [10, 0, 0, 2],
            [0, 0, 0, 0],
            [192, 168, 1, 1],
            [172, 30, 0, 8],
            [100, 64, 0, 1],
            [169, 254, 169, 254],
            [224, 0, 0, 1],
            [198, 19, 1, 1],
            [255, 255, 255, 255],
        ] {
            assert!(!public(address.into()));
        }
        assert!(public([1, 1, 1, 1].into()));
        let mut bytes = [5, 1, 0, 1, 1, 1, 1, 1, 1, 187];
        assert_eq!(destination(&mut &bytes[..]).unwrap().1, 443);
        bytes[8] = 0;
        bytes[9] = 22;
        assert!(destination(&mut &bytes[..]).is_err());
        bytes[1] = 3;
        assert!(destination(&mut &bytes[..]).is_err());
        assert_eq!(browser_args(false), "");
    }
}
