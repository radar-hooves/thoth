//! `thoth start|stop|toggle|cancel`: drive the running app from a terminal or a
//! window manager, over a socket only this user can open. Off unless
//! `integrations.cli_control` is on.

use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::pipeline::ToggleIntent;

const TIMEOUT: Duration = Duration::from_secs(2);

fn socket() -> PathBuf {
    crate::config::data_dir().join("cli.sock")
}

fn intent(command: &str) -> Option<ToggleIntent> {
    match command {
        "start" => Some(ToggleIntent::StartOnly),
        "stop" => Some(ToggleIntent::StopOnly),
        "toggle" => Some(ToggleIntent::Toggle),
        "cancel" => Some(ToggleIntent::Cancel),
        _ => None,
    }
}

/// If the arguments are a command, send it and give the exit code. Anything else
/// (no arguments, `--autostarted`) launches the app as usual.
pub fn run_command() -> Option<i32> {
    let command = std::env::args().nth(1)?;
    intent(&command)?;
    Some(match send(&command) {
        Ok(reply) if reply == "ok" => 0,
        Ok(reply) => {
            eprintln!("thoth: {reply}");
            1
        }
        Err(e) => {
            eprintln!(
                "thoth: is Thoth running, with command-line control on (Settings, under Recording)? {e}"
            );
            1
        }
    })
}

fn send(command: &str) -> std::io::Result<String> {
    let mut stream = UnixStream::connect(socket())?;
    stream.set_read_timeout(Some(TIMEOUT))?;
    stream.write_all(command.as_bytes())?;
    stream.shutdown(std::net::Shutdown::Write)?;
    let mut reply = String::new();
    stream.read_to_string(&mut reply)?;
    Ok(reply)
}

static LISTENING: AtomicBool = AtomicBool::new(false);

/// Listen while command-line control is on, and not at all while it is off.
/// Called at startup and on every settings change, by the single running instance.
pub fn sync() {
    let enabled = crate::config::get_config().is_ok_and(|c| c.integrations.cli_control);
    if enabled {
        if !LISTENING.swap(true, Ordering::SeqCst) {
            listen();
        }
    } else if LISTENING.swap(false, Ordering::SeqCst) {
        // Wake the thread so it sees the flag and closes the socket.
        let _ = UnixStream::connect(socket());
        let _ = std::fs::remove_file(socket());
    }
}

fn listen() {
    let path = socket();
    let _ = std::fs::remove_file(&path);
    let listener = match UnixListener::bind(&path).and_then(|listener| {
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        Ok(listener)
    }) {
        Ok(listener) => listener,
        Err(e) => {
            tracing::warn!("Command-line control unavailable: {e}");
            LISTENING.store(false, Ordering::SeqCst);
            return;
        }
    };
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            if !LISTENING.load(Ordering::SeqCst) {
                break;
            }
            if let Err(e) = serve(stream) {
                tracing::debug!("Command-line request failed: {e}");
            }
        }
    });
}

fn serve(mut stream: UnixStream) -> std::io::Result<()> {
    stream.set_read_timeout(Some(TIMEOUT))?;
    stream.set_write_timeout(Some(TIMEOUT))?;
    let mut command = String::new();
    (&mut stream).take(16).read_to_string(&mut command)?;
    let allowed = crate::config::get_config().is_ok_and(|c| c.integrations.cli_control);
    let reply = match intent(&command) {
        _ if !allowed => "command-line control is off; turn it on in Settings, under Recording",
        None => "unknown command",
        Some(intent) => {
            crate::pipeline::hotkey_toggle(intent);
            "ok"
        }
    };
    stream.write_all(reply.as_bytes())
}
