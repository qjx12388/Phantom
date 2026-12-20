//! Lightweight Unix-domain socket IPC so `+new-window`, `+new-tab`,
//! `+toggle-quick-terminal`, and `+action <action>` forward directly to a
//! running Phantom instance when available.

#[cfg(unix)]
use std::io::{BufRead, BufReader, Write};
#[cfg(unix)]
use std::os::unix::net::{UnixListener, UnixStream};
#[cfg(unix)]
use std::path::PathBuf;
#[cfg(unix)]
use std::time::Duration;

use winit::event_loop::EventLoopProxy;

use crate::AppEvent;

#[cfg(unix)]
pub fn ipc_socket_path() -> PathBuf {
    if let Ok(xdg) = std::env::var("XDG_RUNTIME_DIR")
        && !xdg.is_empty()
    {
        return PathBuf::from(xdg).join("phantom.sock");
    }
    let user = std::env::var("USER")
        .or_else(|_| std::env::var("LOGNAME"))
        .unwrap_or_else(|_| "default".to_owned());
    let safe_user: String = user
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    std::env::temp_dir().join(format!("phantom-{safe_user}.sock"))
}

/// Attempts to deliver an action string (e.g. `"new_window"`, `"new_tab"`,
/// `"toggle_quick_terminal"`, or any Ghostty action) to an already-running
/// Phantom instance. Returns `true` only if the instance acknowledged it.
#[cfg(unix)]
pub fn try_send_action(action: &str) -> bool {
    let path = ipc_socket_path();
    let Ok(mut stream) = UnixStream::connect(&path) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(250)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(250)));
    let line = format!("{}\n", action.trim());
    if stream.write_all(line.as_bytes()).is_err() {
        return false;
    }
    let _ = stream.flush();
    let mut reply = String::new();
    let mut reader = BufReader::new(stream);
    reader.read_line(&mut reply).is_ok() && reply.starts_with("OK")
}

#[cfg(not(unix))]
pub fn try_send_action(_action: &str) -> bool {
    false
}

/// Starts a background listener thread that forwards incoming action lines to
/// the winit event loop via `AppEvent::IpcAction`.
#[cfg(unix)]
pub fn start_ipc_server(proxy: EventLoopProxy<AppEvent>) -> Option<PathBuf> {
    let path = ipc_socket_path();
    // Avoid hijacking a live instance; only remove stale socket files.
    if path.exists() {
        if UnixStream::connect(&path).is_ok() {
            return None;
        }
        let _ = std::fs::remove_file(&path);
    }
    let listener = UnixListener::bind(&path).ok()?;
    let sock_path = path.clone();
    std::thread::Builder::new()
        .name("phantom-ipc".to_owned())
        .spawn(move || {
            for incoming in listener.incoming() {
                let Ok(mut stream) = incoming else {
                    continue;
                };
                let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
                let mut line = String::new();
                let ok = BufReader::new(&stream).read_line(&mut line).is_ok();
                let action = line.trim();
                if ok && !action.is_empty() {
                    if action == "ping"
                        || proxy
                            .send_event(AppEvent::IpcAction(action.to_owned()))
                            .is_ok()
                    {
                        let _ = stream.write_all(b"OK\n");
                    } else {
                        break;
                    }
                }
            }
            let _ = std::fs::remove_file(&sock_path);
        })
        .ok()?;
    Some(path)
}

#[cfg(not(unix))]
pub fn start_ipc_server(_proxy: EventLoopProxy<AppEvent>) -> Option<std::path::PathBuf> {
    None
}
