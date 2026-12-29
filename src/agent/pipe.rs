//! Per-session, local-only Windows pipe. No listener on a TCP port and no
//! command text, page contents or screenshots written to the control directory.
use super::*;
use std::{
    fs::{File, OpenOptions},
    io::{Read, Write},
    os::windows::{
        io::{AsRawHandle, FromRawHandle},
        process::CommandExt,
    },
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::Duration,
};
use windows::{
    Win32::{
        Foundation::{ERROR_PIPE_CONNECTED, HANDLE},
        Storage::FileSystem::{
            FILE_FLAG_FIRST_PIPE_INSTANCE, FlushFileBuffers, PIPE_ACCESS_DUPLEX,
        },
        System::{Com::CoCreateGuid, Pipes::*},
    },
    core::HSTRING,
};
pub type Job = (Value, mpsc::Sender<Value>);

fn frame(stream: &mut File, max: usize) -> Result<Value> {
    let mut size = [0; 4];
    stream.read_exact(&mut size)?;
    let n = u32::from_le_bytes(size) as usize;
    ensure!(n <= max, "Agent message too large");
    let mut bytes = vec![0; n];
    stream.read_exact(&mut bytes)?;
    Ok(serde_json::from_slice(&bytes)?)
}
fn send(stream: &mut File, data: Value, limit: usize) -> Result<()> {
    let bytes = serde_json::to_vec(&data)?;
    ensure!(bytes.len() <= limit, "Agent message too large");
    stream.write_all(&(bytes.len() as u32).to_le_bytes())?;
    stream.write_all(&bytes)?;
    Ok(())
}
fn path(key: &str) -> String {
    format!(r"\\.\pipe\AxiomLightning-{key}")
}
pub fn listen(dir: &Path) -> Result<mpsc::Receiver<Job>> {
    let key = format!("{:032x}", unsafe { CoCreateGuid()? }.to_u128());
    let name = HSTRING::from(path(&key));
    // SAFETY: synchronous local pipe. File takes sole ownership of this handle.
    let handle = unsafe {
        CreateNamedPipeW(
            &name,
            PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_REJECT_REMOTE_CLIENTS,
            1,
            65536,
            65536,
            1000,
            None,
        )
    };
    ensure!(!handle.is_invalid(), "Cannot bind agent pipe");
    let mut file = unsafe { File::from_raw_handle(handle.0) };
    write_json(&dir.join("endpoint.json"), &(key, std::process::id()))?;
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let handle = HANDLE(file.as_raw_handle());
        loop {
            // SAFETY: handle stays open for the life of this thread.
            if let Err(err) = unsafe { ConnectNamedPipe(handle, None) }
                && err.code() != ERROR_PIPE_CONNECTED.to_hresult()
            {
                unsafe {
                    let _ = DisconnectNamedPipe(handle);
                }
                thread::sleep(Duration::from_millis(20));
                continue;
            }
            if let Ok(request) = frame(&mut file, 65536) {
                let (respond, reply) = mpsc::channel();
                if tx.send((request, respond)).is_err() {
                    break;
                }
                if let Ok(data) = reply.recv() {
                    let _ = send(&mut file, data, 16 << 20);
                    unsafe {
                        let _ = FlushFileBuffers(handle);
                    }
                }
            }
            unsafe {
                let _ = DisconnectNamedPipe(handle);
            }
        }
    });
    Ok(rx)
}
fn connect(dir: &Path) -> Option<File> {
    let (key, pid): (String, u32) =
        serde_json::from_slice(&fs::read(dir.join("endpoint.json")).ok()?).ok()?;
    if key.len() != 32 || !key.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let f = OpenOptions::new()
        .read(true)
        .write(true)
        .open(path(&key))
        .ok()?;
    let mut actual = 0;
    unsafe {
        GetNamedPipeServerProcessId(HANDLE(f.as_raw_handle()), &mut actual).ok()?;
    }
    (pid == actual).then_some(f)
}
// The panel must never create or restart workers. Its requests go to an
// already-running process which validates its own generation token.
pub(super) fn existing(dir: &Path, request: &Value) -> Result<Value> {
    let mut file = connect(dir).context("Сеанс занят или уже закрыт")?;
    send(&mut file, request.clone(), 2048)?;
    let mut response = frame(&mut file, 128 << 10)?;
    if let Some(error) = response["error"].as_str() {
        anyhow::bail!("{error}");
    }
    Ok(response["result"].take())
}
pub fn call(dir: &Path, name: &str, request: Value) -> Result<Value> {
    fs::create_dir_all(dir)?;
    let mut spawned = false;
    for _ in 0..240 {
        if super::running(dir) {
            if let Some(mut file) = connect(dir) {
                send(&mut file, request, 65536)?;
                let mut reply = frame(&mut file, 16 << 20)?;
                if let Some(error) = reply["error"].as_str() {
                    anyhow::bail!("{error}");
                }
                return Ok(reply["result"].take());
            }
        } else if !spawned {
            let mut child = Command::new(std::env::current_exe()?)
                .args(["--lightning-agent-host", name])
                .env_remove("WEBVIEW2_USER_DATA_FOLDER")
                .env_remove("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS")
                .env_remove("WEBVIEW2_BROWSER_EXECUTABLE_FOLDER")
                .env_remove("WEBVIEW2_PIPE_FOR_SCRIPT_DEBUGGER")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .creation_flags(0x08000000)
                .spawn()?;
            thread::spawn(move || {
                let _ = child.wait();
            });
            spawned = true;
        }
        thread::sleep(Duration::from_millis(50));
    }
    anyhow::bail!("Agent not ready or busy")
}
