//! Native Hyprland global shortcuts via `hyprctl` binds + a FIFO.
//!
//! On Hyprland the XDG GlobalShortcuts portal registers a shortcut but never
//! actually binds a key (the binding comes back empty), so global hotkeys never
//! fire. Instead we bind directly with `hyprctl keyword bind`, whose `exec`
//! dispatcher writes the shortcut id to a FIFO we listen on; each id is then
//! routed through [`super::manager::dispatch_shortcut_action`] — the same
//! dispatcher the X11/macOS plugin callback uses, so behaviour is identical.

use std::process::Command;
use tauri::{AppHandle, Runtime};

/// Whether the current session is Hyprland.
pub fn is_hyprland() -> bool {
    std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some()
}

/// Whether Hyprland runs a Lua config. That provider rejects `keyword` and the
/// hyprlang `dispatch` syntax. Older releases have no `status` and read as no.
pub(crate) fn is_lua_config() -> bool {
    Command::new("hyprctl")
        .args(["status", "-j"])
        .output()
        .ok()
        .and_then(|o| serde_json::from_slice::<serde_json::Value>(&o.stdout).ok())
        .is_some_and(|status| status["configProvider"] == "lua")
}

/// Run `hyprctl` and require its `ok` reply: some rejections exit 0.
fn hyprctl_ok(args: &[&str]) -> Result<(), String> {
    let out = Command::new("hyprctl")
        .args(args)
        .output()
        .map_err(|e| e.to_string())?;
    let reply = String::from_utf8_lossy(&out.stdout);
    if out.status.success() && reply.trim() == "ok" {
        Ok(())
    } else {
        Err(reply.trim().to_string())
    }
}

/// Turn a "MODS, key" bind string into the Lua form, "MOD + MOD + key".
fn lua_keys(bind: &str) -> String {
    let (modifiers, key) = bind.split_once(", ").unwrap_or(("", bind));
    modifiers
        .split_whitespace()
        .chain([key])
        .collect::<Vec<_>>()
        .join(" + ")
}

fn fifo_path() -> String {
    match std::env::var("XDG_RUNTIME_DIR") {
        Ok(dir) if !dir.is_empty() => format!("{dir}/thoth-shortcuts.fifo"),
        _ => format!("/tmp/thoth-shortcuts-{}.fifo", std::process::id()),
    }
}

/// Set up native Hyprland binds and the FIFO listener.
pub fn setup<R: Runtime>(app: &AppHandle<R>) {
    start_fifo_listener(app.clone());
    bind_shortcuts();
}

/// Convert a Tauri accelerator ("CommandOrControl+Shift+Space", "ShiftRight")
/// into a Hyprland "MODS, key" bind string. Modifier-only keys use keycodes,
/// which are more reliable than key names across keyboard layouts.
fn accelerator_to_hyprland_bind(accel: &str) -> String {
    let mut modifiers = Vec::new();
    let mut key = String::new();
    for part in accel.split('+') {
        match part {
            "CommandOrControl" | "CmdOrCtrl" | "Control" | "Ctrl" => modifiers.push("CTRL"),
            "Shift" => modifiers.push("SHIFT"),
            "Alt" | "Option" => modifiers.push("ALT"),
            "Meta" | "Super" | "Command" | "Cmd" => modifiers.push("SUPER"),
            "ShiftRight" => key = "code:62".to_string(),
            "ShiftLeft" => key = "code:42".to_string(),
            "ControlRight" => key = "code:97".to_string(),
            "ControlLeft" => key = "code:29".to_string(),
            "AltRight" => key = "code:100".to_string(),
            "AltLeft" => key = "code:56".to_string(),
            other => key = other.to_lowercase(),
        }
    }
    format!("{}, {}", modifiers.join(" "), key)
}

/// Modifier-only accelerators fire on release, so they need `bindr`, not `bind`.
fn is_modifier_only(accel: &str) -> bool {
    matches!(
        accel,
        "ShiftRight" | "ShiftLeft" | "ControlRight" | "ControlLeft" | "AltRight" | "AltLeft"
    )
}

/// Bind the configured shortcuts through `hyprctl`.
fn bind_shortcuts() {
    use crate::shortcuts::manager::shortcut_ids;

    let cfg = match crate::config::get_config() {
        Ok(c) => c,
        Err(e) => {
            tracing::error!("Hyprland binds: failed to load config: {e}");
            return;
        }
    };

    let fifo = fifo_path();
    let mut binds: Vec<(&str, String)> = vec![(
        shortcut_ids::TOGGLE_RECORDING,
        cfg.shortcuts.toggle_recording.clone(),
    )];
    if let Some(alt) = cfg.shortcuts.toggle_recording_alt.clone() {
        binds.push((shortcut_ids::TOGGLE_RECORDING_ALT, alt));
    }
    if let Some(copy) = cfg.shortcuts.copy_last.clone() {
        binds.push((shortcut_ids::COPY_LAST_TRANSCRIPTION, copy));
    }
    if let Some(history) = cfg.shortcuts.open_history.clone() {
        binds.push((shortcut_ids::OPEN_HISTORY, history));
    }
    if let Some(cancel) = cfg.shortcuts.cancel_recording.clone() {
        binds.push((shortcut_ids::CANCEL_RECORDING, cancel));
    }

    let lua = is_lua_config();
    for (id, accel) in binds {
        if accel.is_empty() {
            continue;
        }
        let bind = accelerator_to_hyprland_bind(&accel);
        let bind_type = if is_modifier_only(&accel) {
            "bindr"
        } else {
            "bind"
        };

        let command = format!("echo {id} > {fifo}");
        let result = if lua {
            let keys = lua_keys(&bind);
            // Fails when nothing is bound yet, which is fine.
            let _ = hyprctl_ok(&["eval", &format!("hl.unbind({keys:?})")]);
            let flags = if is_modifier_only(&accel) {
                ", { release = true }"
            } else {
                ""
            };
            hyprctl_ok(&[
                "eval",
                &format!("hl.bind({keys:?}, hl.dsp.exec_cmd({command:?}){flags})"),
            ])
        } else {
            // Clear any stale binds (both variants) before rebinding.
            for unbind in ["unbind", "unbindr"] {
                let _ = hyprctl_ok(&["keyword", unbind, &bind]);
            }
            hyprctl_ok(&["keyword", bind_type, &format!("{bind}, exec, {command}")])
        };

        match result {
            Ok(()) => tracing::info!("Hyprland bind '{id}' -> {bind} ({bind_type})"),
            Err(e) => tracing::error!("hyprctl {bind_type} failed for '{id}': {e}"),
        }
    }
}

/// Create the FIFO and route each id written to it through the dispatcher.
fn start_fifo_listener<R: Runtime>(app: AppHandle<R>) {
    use std::fs;
    use std::io::{BufRead, BufReader};

    let path = fifo_path();
    let _ = fs::remove_file(&path);
    match Command::new("mkfifo").arg(&path).status() {
        Ok(s) if s.success() => {}
        Ok(s) => {
            tracing::error!("mkfifo failed with status {s}");
            return;
        }
        Err(e) => {
            tracing::error!("Failed to run mkfifo: {e}");
            return;
        }
    }
    tracing::info!("Hyprland shortcut FIFO listening at {path}");

    std::thread::spawn(move || {
        loop {
            // Opening blocks until a writer (the hyprctl `exec`) opens the FIFO.
            let file = match fs::File::open(&path) {
                Ok(f) => f,
                Err(e) => {
                    tracing::error!("Failed to open FIFO for reading: {e}");
                    return;
                }
            };
            for line in BufReader::new(file).lines().map_while(Result::ok) {
                let id = line.trim();
                if id.is_empty() {
                    continue;
                }
                crate::shortcuts::manager::dispatch_shortcut_action(
                    &app,
                    id,
                    crate::shortcuts::manager::Edge::Press,
                );
            }
            // Writer closed (EOF) — loop back, reopen, wait for the next write.
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lua_keys_joins_modifiers_and_key() {
        let lua = |accel| lua_keys(&accelerator_to_hyprland_bind(accel));
        assert_eq!(lua("CommandOrControl+Shift+Space"), "CTRL + SHIFT + space");
        assert_eq!(lua("F13"), "f13");
        assert_eq!(lua("ShiftRight"), "code:62");
    }
}
