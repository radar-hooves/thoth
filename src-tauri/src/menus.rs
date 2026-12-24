//! The macOS menu bar, and showing the History window from a menu or shortcut.
//! Menu events of both menus reach `tray::handle_menu_event`.

use tauri::menu::MenuItem;
use tauri::{AppHandle, Emitter, Runtime};

use crate::tray::menu_ids;

/// Set the menu bar. A no-op away from macOS.
pub fn bar(app: &AppHandle) -> tauri::Result<()> {
    let item =
        |id: &str, text: &str, key: Option<&str>| MenuItem::with_id(app, id, text, true, key);
    let transcribe = item(
        menu_ids::TRANSCRIBE,
        "Transcribe File…",
        Some("CmdOrCtrl+O"),
    )?;
    let export = item(menu_ids::EXPORT, "Export…", None)?;
    let find = item(menu_ids::FIND, "Find…", Some("CmdOrCtrl+F"))?;
    let history = item(menu_ids::HISTORY, "History", None)?;
    let statistics = item(menu_ids::STATISTICS, "Statistics", None)?;
    let github = item(menu_ids::GITHUB, "Thoth on GitHub", None)?;

    desktop_shell::menus::bar(
        app,
        &desktop_shell::menus::Bar {
            file: &[&transcribe, &export],
            edit: &[&find],
            view: &[&history, &statistics],
            help: &[&github],
            ..Default::default()
        },
    )
}

/// Show the History window and tell its page what was asked for.
pub(crate) fn show_history<R: Runtime>(app: &AppHandle<R>, command: &str) {
    desktop_shell::window::show(app, "history");
    if let Err(e) = app.emit_to("history", "history-command", command) {
        tracing::warn!("Failed to emit history-command: {}", e);
    }
}
