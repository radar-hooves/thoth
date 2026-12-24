//! Tauri command handlers
//!
//! This module contains all IPC commands that can be invoked from the frontend.

use crate::error::Error;
use tauri::{AppHandle, Manager};

/// Open the settings window, on `tab` if given.
#[tauri::command]
pub fn open_settings(app: AppHandle, tab: Option<String>) {
    desktop_shell::settings::open(&app, tab.as_deref());
}

/// The name of the app `paste_to_previous_app` would paste into; `None` when
/// unknown, and away from macOS.
#[tauri::command]
pub fn paste_target() -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        crate::platform::macos::previous_app().map(|(_, name)| name)
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

/// Hide History, bring the previous app forward and paste `text` into it. On
/// failure History is shown again.
#[tauri::command]
pub async fn paste_to_previous_app(app: AppHandle, text: String) -> Result<(), Error> {
    let pasted = crate::pipeline::paste_keeping_clipboard(text, leave_history(&app)).await;
    if pasted.is_err() {
        desktop_shell::window::show(&app, "history");
    }
    pasted
}

fn hide_history(app: &AppHandle) -> Result<(), Error> {
    if let Some(window) = app.get_webview_window("history") {
        window
            .hide()
            .map_err(|e| format!("Failed to hide History: {e}"))?;
    }
    Ok(())
}

/// Hide History and return once the previous app is really in front.
#[cfg(target_os = "macos")]
async fn leave_history(app: &AppHandle) -> Result<(), Error> {
    use crate::platform::macos;

    let (pid, name) = macos::previous_app().ok_or("There is no app to paste into")?;
    hide_history(app)?;
    app.run_on_main_thread(move || macos::activate(pid))
        .map_err(|e| format!("Failed to activate {name}: {e}"))?;
    for _ in 0..30 {
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        if macos::is_frontmost(pid) {
            return Ok(());
        }
    }
    Err(format!("{name} did not come to the front, so nothing was pasted").into())
}

/// Hide History and give the window manager time to move focus.
#[cfg(not(target_os = "macos"))]
async fn leave_history(app: &AppHandle) -> Result<(), Error> {
    hide_history(app)?;
    tokio::time::sleep(std::time::Duration::from_millis(150)).await;
    Ok(())
}

/// Open a URL in the system's default browser
#[tauri::command]
pub async fn open_url(url: &str) -> Result<(), Error> {
    // Only allow http/https URLs for security
    if !url.starts_with("https://") && !url.starts_with("http://") {
        return Err("Only http:// and https:// URLs are allowed"
            .to_string()
            .into());
    }

    // `open` selects the platform launcher (open / xdg-open / cmd start); the
    // detached variant returns without waiting on the spawned browser process,
    // matching the previous fire-and-forget behaviour.
    open::that_detached(url).map_err(|e| format!("Failed to open URL: {}", e).into())
}

/// Set dock icon visibility (macOS) and persist to config
#[tauri::command]
pub async fn set_show_in_dock(app: AppHandle, show: bool) -> Result<(), Error> {
    // Update config
    crate::config::patch_config(serde_json::json!({ "general": { "show_in_dock": show } }))
        .map_err(|e| format!("Failed to save config: {}", e))?;

    desktop_shell::dock::show(&app, show);

    tracing::info!("Dock visibility set to: {}", show);
    Ok(())
}

/// Get current dock visibility setting
#[tauri::command]
pub fn get_show_in_dock() -> bool {
    crate::config::get_config()
        .map(|c| c.general.show_in_dock)
        .unwrap_or(false)
}

/// Set the audio input device and persist to config
///
/// Also cools down the warm stream so the next recording opens the new device.
#[tauri::command]
pub async fn set_audio_device(device_id: Option<String>) -> Result<(), Error> {
    crate::config::patch_config(serde_json::json!({ "audio": { "device_id": device_id } }))
        .map_err(|e| format!("Failed to save audio device: {}", e))?;
    // Cool down the warm stream — the new device must be opened fresh.
    crate::audio::cool_down_recording();
    tracing::info!("Audio device set to: {:?}", device_id);
    Ok(())
}
