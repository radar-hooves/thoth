//! System tray setup and event handling
//!
//! Provides a dynamic system tray with recording state awareness and quick
//! actions, and handles the events of this menu and the menu bar. "Settings…"
//! and "Quit" are the desktop shell's own.

use parking_lot::RwLock;
use std::sync::OnceLock;
use tauri::{
    AppHandle, Emitter, Manager,
    image::Image,
    menu::{IsMenuItem, Menu, MenuItemBuilder, PredefinedMenuItem, SubmenuBuilder},
    tray::TrayIconBuilder,
};

use crate::audio;
use crate::config;
use crate::database;
use crate::enhancement;
use crate::platform;
use crate::shortcuts::manager::shortcut_ids;
use crate::transcription;
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

// =============================================================================
// Tray State Management
// =============================================================================

/// Global tray state
static TRAY_STATE: OnceLock<RwLock<TrayState>> = OnceLock::new();

/// Current state of the tray
#[derive(Debug, Clone, Default)]
struct TrayState {
    /// Whether recording is in progress
    is_recording: bool,
    /// Last transcription text (truncated for display)
    last_transcription: Option<String>,
}

/// Get the global tray state instance
fn get_tray_state() -> &'static RwLock<TrayState> {
    TRAY_STATE.get_or_init(|| RwLock::new(TrayState::default()))
}

/// Menu item IDs
pub(crate) mod menu_ids {
    pub const STATUS: &str = "status";
    pub const TOGGLE_RECORDING: &str = "toggle_recording";
    pub const COPY_LAST: &str = "copy_last";
    pub const TRANSCRIBE: &str = "transcribe";
    pub const HISTORY: &str = "history";
    pub const STATISTICS: &str = "statistics";
    pub const FIND: &str = "find";
    pub const EXPORT: &str = "export";
    pub const FINISH_SETUP: &str = "finish_setup";
    pub const GITHUB: &str = "github";
    /// Prefix for audio device menu items (double-colon avoids ambiguity
    /// with cpal DeviceId format which contains single colons)
    pub const INPUT_SOURCE_PREFIX: &str = "audio_device::";
    pub const INPUT_SOURCE_DEFAULT: &str = "audio_device::__default__";
    /// Prefix for prompt template menu items
    pub const PROMPT_PREFIX: &str = "prompt::";
    /// Toggle AI enhancement on/off
    pub const AI_ENHANCEMENT_TOGGLE: &str = "ai_enhancement_toggle";
    /// Prefix for transcription model menu items
    pub const MODEL_PREFIX: &str = "model::";
}

// =============================================================================
// Tray Setup
// =============================================================================

/// Set up the system tray with menu
pub fn setup_tray(app: &tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    // Load the most recent transcription from the database (if any)
    let last_transcription = database::transcription::latest_text().ok().flatten();

    // Store it in tray state so rebuild_tray_menu picks it up later
    if let Some(ref text) = last_transcription {
        let mut state = get_tray_state().write();
        state.last_transcription = Some(text.clone());
    }

    // Enumerate audio devices and read config
    let devices = audio::device::list_input_devices();
    let cfg = config::get_config().ok();
    let selected_device_id = cfg.as_ref().and_then(|c| c.audio.device_id.clone());
    let enhancement_enabled = cfg.as_ref().is_some_and(|c| c.enhancement.enabled);
    let active_prompt_id = cfg
        .as_ref()
        .map(|c| c.enhancement.prompt_id.clone())
        .unwrap_or_else(|| "fix-grammar".to_string());

    // Build initial menu
    let menu = build_tray_menu(
        app,
        false,
        last_transcription.as_deref(),
        &devices,
        selected_device_id.as_deref(),
        enhancement_enabled,
        &active_prompt_id,
        cfg.as_ref().map(|c| &c.shortcuts),
    )?;

    // Create tray icon
    let icon = create_idle_icon();

    // Get shortcut hint for tooltip
    let shortcut_hint = get_shortcut_hint();

    // Build tray (template icon = macOS auto-tints for light/dark mode)
    let _tray = TrayIconBuilder::with_id("main")
        .icon_templated(icon)
        .menu(&menu)
        .tooltip(format!("Thoth - Voice Transcription\n{}", shortcut_hint))
        .show_menu_on_left_click(true)
        .build(app)?;

    tracing::info!("System tray initialised");

    Ok(())
}

/// The shortcut to show beside a menu item, if a menu can show it. A bare
/// modifier (right Shift, the macOS default record key) has no menu key
/// equivalent: muda refuses it and the whole tray fails to build.
fn menu_accelerator(key: &str) -> Option<&str> {
    (!key.is_empty() && !crate::keyboard_service::is_modifier_shortcut(key)).then_some(key)
}

/// Build the tray menu with current state
// All args represent distinct, independent menu state; grouping would add
// indirection without simplifying callers.
#[allow(clippy::too_many_arguments)]
fn build_tray_menu(
    app: &impl Manager<tauri::Wry>,
    is_recording: bool,
    last_transcription: Option<&str>,
    devices: &[audio::device::AudioDevice],
    selected_device_id: Option<&str>,
    enhancement_enabled: bool,
    active_prompt_id: &str,
    shortcuts: Option<&config::ShortcutConfig>,
) -> Result<Menu<tauri::Wry>, Box<dyn std::error::Error>> {
    // Status item (non-interactive, coloured dot as visual indicator)
    let gap = if is_recording { None } else { setup_gap() };
    let status_text = if is_recording {
        "🔴 Recording..."
    } else {
        gap.unwrap_or("🟢 Ready")
    };
    let status = MenuItemBuilder::with_id(menu_ids::STATUS, status_text)
        .enabled(false)
        .build(app)?;

    let finish_setup = gap
        .map(|_| MenuItemBuilder::with_id(menu_ids::FINISH_SETUP, "Finish Setup…").build(app))
        .transpose()?;

    let separator1 = PredefinedMenuItem::separator(app)?;

    // Input Source submenu with checkable device items
    let input_source_submenu = build_input_source_submenu(app, devices, selected_device_id)?;

    // Model submenu (downloaded models with active tick)
    let model_submenu = build_model_submenu(app)?;

    // AI Enhancement submenu (always visible)
    let ai_submenu = build_ai_submenu(app, enhancement_enabled, active_prompt_id)?;

    let separator_input = PredefinedMenuItem::separator(app)?;

    // Toggle recording item
    let recording_text = if is_recording {
        "Stop Recording"
    } else {
        "Start Recording"
    };
    let mut toggle_builder = MenuItemBuilder::with_id(menu_ids::TOGGLE_RECORDING, recording_text);
    if let Some(key) = shortcuts.and_then(|sc| menu_accelerator(&sc.toggle_recording)) {
        toggle_builder = toggle_builder.accelerator(key);
    }
    let toggle_recording = toggle_builder.build(app)?;

    let separator2 = PredefinedMenuItem::separator(app)?;

    // Copy last transcription
    let mut copy_builder = MenuItemBuilder::with_id(menu_ids::COPY_LAST, "Copy Last Transcription")
        .enabled(last_transcription.is_some());
    if let Some(key) = shortcuts
        .and_then(|sc| sc.copy_last.as_deref())
        .and_then(menu_accelerator)
    {
        copy_builder = copy_builder.accelerator(key);
    }
    let copy_last = copy_builder.build(app)?;

    let transcribe =
        MenuItemBuilder::with_id(menu_ids::TRANSCRIBE, "Transcribe File…").build(app)?;
    let history = MenuItemBuilder::with_id(menu_ids::HISTORY, "History…").build(app)?;

    let mut own: Vec<&dyn IsMenuItem<tauri::Wry>> = vec![&status];
    if let Some(item) = &finish_setup {
        own.push(item);
    }
    own.extend([
        &separator1 as &dyn IsMenuItem<tauri::Wry>,
        &input_source_submenu,
        &model_submenu,
        &ai_submenu,
        &separator_input,
        &toggle_recording,
        &separator2,
        &copy_last,
    ]);

    Ok(desktop_shell::menus::tray(
        app,
        &own,
        &[&transcribe, &history],
    )?)
}

/// What still stops dictation, as the status line says it.
pub(crate) fn setup_gap() -> Option<&'static str> {
    let permissions = platform::permissions();
    if !permissions.microphone {
        Some("🟡 Microphone Permission Required")
    } else if !permissions.accessibility {
        Some("🟡 Accessibility Permission Required")
    } else if !transcription::download::check_model_downloaded(None) {
        Some("🟡 No Model Downloaded")
    } else {
        None
    }
}

/// Tick prefix for the selected device in the submenu
const SELECTED_PREFIX: &str = "✓ ";
/// Padding to align unselected items with the tick
const UNSELECTED_PREFIX: &str = "   ";

/// Build the "Input Source" submenu listing audio input devices.
///
/// Uses regular `MenuItem`s with a text bullet prefix instead of `CheckMenuItem`
/// to avoid macOS auto-toggling checkmarks on click (which causes two items to
/// appear checked until the menu is rebuilt).
fn build_input_source_submenu(
    app: &impl Manager<tauri::Wry>,
    devices: &[audio::device::AudioDevice],
    selected_device_id: Option<&str>,
) -> Result<tauri::menu::Submenu<tauri::Wry>, Box<dyn std::error::Error>> {
    let is_default_selected = selected_device_id.is_none();

    // "System Default" label includes the actual default device name
    let default_device_name = devices
        .iter()
        .find(|d| d.is_default)
        .map(|d| d.name.as_str())
        .unwrap_or("Unknown");
    let prefix = if is_default_selected {
        SELECTED_PREFIX
    } else {
        UNSELECTED_PREFIX
    };
    let default_label = format!("{}System Default ({})", prefix, default_device_name);

    let default_item =
        MenuItemBuilder::with_id(menu_ids::INPUT_SOURCE_DEFAULT, &default_label).build(app)?;

    let mut submenu = SubmenuBuilder::new(app, "Input Source").item(&default_item);

    if !devices.is_empty() {
        submenu = submenu.separator();
    }

    // Build items for each device
    let device_items: Vec<tauri::menu::MenuItem<tauri::Wry>> = devices
        .iter()
        .map(|device| {
            let menu_id = format!("{}{}", menu_ids::INPUT_SOURCE_PREFIX, device.id);
            let is_selected = selected_device_id == Some(device.id.as_str());
            let prefix = if is_selected {
                SELECTED_PREFIX
            } else {
                UNSELECTED_PREFIX
            };
            let suffix = if device.is_default { " (Default)" } else { "" };
            let label = format!("{}{}{}", prefix, device.name, suffix);
            MenuItemBuilder::with_id(menu_id, &label).build(app)
        })
        .collect::<Result<Vec<_>, _>>()?;

    for item in &device_items {
        submenu = submenu.item(item);
    }

    Ok(submenu.build()?)
}

/// Human-friendly label for a model type backend.
fn backend_label(model_type: &str) -> &'static str {
    match model_type {
        "whisper_ggml" => "Whisper",
        "nemo_transducer" => "Parakeet",
        "nemo_streaming_transducer" => "Live",
        "fluidaudio_coreml" => "Neural Engine",
        _ => "Unknown",
    }
}

/// Build the "Model" submenu listing downloaded transcription models.
///
/// Only shows models that are downloaded **and** whose backend is available in
/// this build, so users cannot select a model they cannot actually use.
fn build_model_submenu(
    app: &impl Manager<tauri::Wry>,
) -> Result<tauri::menu::Submenu<tauri::Wry>, Box<dyn std::error::Error>> {
    let manifest = transcription::manifest::get_fallback_manifest();

    let selected_id = config::get_config()
        .ok()
        .and_then(|c| c.transcription.model_id.clone());

    // Collect downloaded + backend-available models
    let available: Vec<_> = manifest
        .models
        .iter()
        .filter(|m| {
            transcription::manifest::is_backend_available(&m.model_type)
                && transcription::manifest::is_model_downloaded(m)
        })
        .collect();

    let mut submenu = SubmenuBuilder::new(app, "Model");

    if available.is_empty() {
        let empty = MenuItemBuilder::with_id("model_none", "No Models Downloaded")
            .enabled(false)
            .build(app)?;
        submenu = submenu.item(&empty);
    } else {
        let items: Vec<tauri::menu::MenuItem<tauri::Wry>> = available
            .iter()
            .map(|model| {
                let is_selected = selected_id
                    .as_deref()
                    .map(|id| id == model.id)
                    .unwrap_or(model.recommended);
                let prefix = if is_selected {
                    SELECTED_PREFIX
                } else {
                    UNSELECTED_PREFIX
                };
                let label = format!(
                    "{}{} ({})",
                    prefix,
                    model.name,
                    backend_label(&model.model_type)
                );
                let menu_id = format!("{}{}", menu_ids::MODEL_PREFIX, model.id);
                MenuItemBuilder::with_id(menu_id, &label).build(app)
            })
            .collect::<Result<Vec<_>, _>>()?;

        for item in &items {
            submenu = submenu.item(item);
        }
    }

    Ok(submenu.build()?)
}

/// Build the "AI Enhancement" submenu with enable toggle, model info, and prompt selection.
///
/// Always visible in the tray. Layout:
/// - Enabled/Disabled toggle
/// - Model: <name> (disabled info item)
/// - separator
/// - Prompt list (selectable when enabled, tick on active)
fn build_ai_submenu(
    app: &impl Manager<tauri::Wry>,
    enhancement_enabled: bool,
    active_prompt_id: &str,
) -> Result<tauri::menu::Submenu<tauri::Wry>, Box<dyn std::error::Error>> {
    let toggle_label = if enhancement_enabled {
        "Enabled"
    } else {
        "Disabled"
    };
    let toggle_item =
        MenuItemBuilder::with_id(menu_ids::AI_ENHANCEMENT_TOGGLE, toggle_label).build(app)?;

    // Show configured model (read from config cache)
    let model_name = config::get_config()
        .map(|c| c.enhancement.model.clone())
        .unwrap_or_default();
    let model_label = if model_name.is_empty() {
        "Model: Not Set".to_string()
    } else {
        format!("Model: {}", model_name)
    };
    let model_item = MenuItemBuilder::with_id("ai_model_info", &model_label)
        .enabled(false)
        .build(app)?;

    let mut submenu = SubmenuBuilder::new(app, "AI Enhancement")
        .item(&toggle_item)
        .item(&model_item)
        .separator();

    let prompts = enhancement::get_all_prompts();

    // If the active prompt doesn't exist, fall back to fix-grammar and update config
    let active_id = if prompts.iter().any(|p| p.id == active_prompt_id) {
        active_prompt_id.to_string()
    } else {
        let fallback = "fix-grammar".to_string();
        let _ =
            config::patch_config(serde_json::json!({ "enhancement": { "prompt_id": fallback } }));
        fallback
    };

    for prompt in &prompts {
        let menu_id = format!("{}{}", menu_ids::PROMPT_PREFIX, prompt.id);
        let is_selected = enhancement_enabled && prompt.id == active_id;
        let prefix = if is_selected {
            SELECTED_PREFIX
        } else {
            UNSELECTED_PREFIX
        };
        let suffix = if prompt.is_builtin { "" } else { " (Custom)" };

        let name = menu_label(&prompt.name);

        let label = format!("{}{}{}", prefix, name, suffix);
        let item = MenuItemBuilder::with_id(menu_id, &label)
            .enabled(enhancement_enabled)
            .build(app)?;
        submenu = submenu.item(&item);
    }

    Ok(submenu.build()?)
}

/// Get shortcut hint for tooltip
fn get_shortcut_hint() -> String {
    match config::get_config() {
        Ok(cfg) => {
            let shortcut = &cfg.shortcuts.toggle_recording;
            format!("Press {} to record", shortcut)
        }
        Err(_) => "Press F13 to record".to_string(),
    }
}

// =============================================================================
// Tray Icon Creation
// =============================================================================

/// Pre-rendered 𓅝 ibis hieroglyph tray icons (Noto Sans Egyptian Hieroglyphs)
static TRAY_IDLE_PNG: &[u8] = include_bytes!("../icons/tray-idle-44.png");
#[cfg(target_os = "linux")]
static TRAY_IDLE_LIGHT_PNG: &[u8] = include_bytes!("../icons/tray-idle-light-44.png");
static TRAY_RECORDING_PNG: &[u8] = include_bytes!("../icons/tray-recording-44.png");

/// Detect if the system is using a dark theme (Linux only)
#[cfg(target_os = "linux")]
fn is_dark_theme() -> bool {
    // Check GNOME/GTK theme preference
    // Try gsettings first (most reliable for GNOME)
    if let Ok(output) = std::process::Command::new("gsettings")
        .args(["get", "org.gnome.desktop.interface", "color-scheme"])
        .output()
    {
        let stdout = String::from_utf8_lossy(&output.stdout);
        if stdout.contains("'prefer-dark'") || stdout.contains("'dark'") {
            return true;
        }
        if stdout.contains("'prefer-light'") || stdout.contains("'light'") {
            return false;
        }
    }

    // Fallback: check GTK theme name
    if let Ok(output) = std::process::Command::new("gsettings")
        .args(["get", "org.gnome.desktop.interface", "gtk-theme"])
        .output()
    {
        let stdout = String::from_utf8_lossy(&output.stdout).to_lowercase();
        if stdout.contains("dark") || stdout.contains("adwaita-dark") {
            return true;
        }
    }

    // Check environment variable
    if let Ok(theme) = std::env::var("GTK_THEME") {
        let theme_lower = theme.to_lowercase();
        if theme_lower.contains("dark") {
            return true;
        }
    }

    // KDE/Plasma fallback: GNOME's gsettings is absent or empty there. Read the
    // active colour scheme from kdeglobals, where a dark scheme name contains
    // "dark" (e.g. "BreezeDark").
    if let Some(home) = dirs::home_dir() {
        let kdeglobals = home.join(".config").join("kdeglobals");
        if let Ok(contents) = std::fs::read_to_string(&kdeglobals) {
            for line in contents.lines() {
                if let Some(scheme) = line.trim().strip_prefix("ColorScheme=") {
                    if scheme.to_lowercase().contains("dark") {
                        return true;
                    }
                    // A non-dark scheme is an explicit light signal.
                    return false;
                }
            }
        }
    }

    // No desktop reported a preference (non-GNOME/KDE compositor, or detection
    // tools absent). Default to the light icon and note it so a user with a
    // mismatched tray icon can report which desktop they run.
    tracing::debug!(
        "Could not detect a system colour scheme (no gsettings/kdeglobals/GTK_THEME signal); \
         defaulting to the light-theme tray icon"
    );
    false
}

/// Create the idle tray icon (theme-aware on Linux)
fn create_idle_icon() -> Image<'static> {
    #[cfg(target_os = "linux")]
    {
        // On Linux, use white icon for dark themes, black for light themes
        if is_dark_theme() {
            return Image::from_bytes(TRAY_IDLE_LIGHT_PNG)
                .expect("embedded light idle tray icon is valid PNG");
        }
    }

    Image::from_bytes(TRAY_IDLE_PNG).expect("embedded idle tray icon is valid PNG")
}

/// Create the recording tray icon (Scribe's Amber #D08B3E)
fn create_recording_icon() -> Image<'static> {
    Image::from_bytes(TRAY_RECORDING_PNG).expect("embedded recording tray icon is valid PNG")
}

// =============================================================================
// State Updates
// =============================================================================

/// Update the tray to reflect recording state
pub fn set_recording_state(app: &AppHandle, is_recording: bool) {
    // Update internal state
    {
        let mut state = get_tray_state().write();
        state.is_recording = is_recording;
    }

    // Update tray icon
    if let Some(tray) = app.tray_by_id("main") {
        // Idle = template (macOS auto-tints), recording = coloured
        let result = if is_recording {
            tray.set_icon(Some(create_recording_icon()))
        } else {
            tray.set_icon_templated(Some(create_idle_icon()))
        };
        if let Err(e) = result {
            tracing::warn!("Failed to update tray icon: {}", e);
        }
    }

    // Update menu
    rebuild_tray_menu(app);
}

/// Update the tray with the latest transcription
pub fn set_last_transcription(app: &AppHandle, text: Option<String>) {
    // Update internal state
    {
        let mut state = get_tray_state().write();
        state.last_transcription = text;
    }

    // Update menu
    rebuild_tray_menu(app);
}

/// Rebuild the tray menu with current state
pub(crate) fn rebuild_tray_menu(app: &AppHandle) {
    // Enumerate devices and read config outside of any lock to avoid
    // blocking tray state updates during CoreAudio enumeration
    let devices = audio::device::list_input_devices();
    let cfg = config::get_config().ok();
    let selected_device_id = cfg.as_ref().and_then(|c| c.audio.device_id.clone());
    let enhancement_enabled = cfg.as_ref().is_some_and(|c| c.enhancement.enabled);
    let active_prompt_id = cfg
        .as_ref()
        .map(|c| c.enhancement.prompt_id.clone())
        .unwrap_or_else(|| "fix-grammar".to_string());

    let state = get_tray_state().read();

    // Try to get last transcription from database if not in state
    let last_text = state
        .last_transcription
        .clone()
        .or_else(|| database::transcription::latest_text().ok().flatten());

    match build_tray_menu(
        app,
        state.is_recording,
        last_text.as_deref(),
        &devices,
        selected_device_id.as_deref(),
        enhancement_enabled,
        &active_prompt_id,
        cfg.as_ref().map(|c| &c.shortcuts),
    ) {
        Ok(menu) => {
            drop(state); // Release lock before menu operations
            if let Some(tray) = app.tray_by_id("main")
                && let Err(e) = tray.set_menu(Some(menu))
            {
                tracing::warn!("Failed to update tray menu: {}", e);
            }
        }
        Err(e) => {
            tracing::error!("Failed to build tray menu: {}", e);
        }
    }
}

// =============================================================================
// Event Handlers
// =============================================================================

/// What a menu item id asks for. Parsed apart from the handlers so every id the
/// menus can emit is tested to reach one.
#[derive(Debug, PartialEq, Eq)]
enum MenuAction {
    Shortcut(&'static str),
    /// Show History and hand its page this command.
    History(&'static str),
    FinishSetup,
    GitHub,
    ToggleEnhancement,
    SelectModel(String),
    SelectPrompt(String),
    SelectAudioDevice(Option<String>),
    Unknown,
}

fn menu_action(id: &str) -> MenuAction {
    match id {
        menu_ids::TOGGLE_RECORDING => MenuAction::Shortcut(shortcut_ids::TOGGLE_RECORDING),
        menu_ids::COPY_LAST => MenuAction::Shortcut(shortcut_ids::COPY_LAST_TRANSCRIPTION),
        menu_ids::TRANSCRIBE => MenuAction::History("transcribe"),
        menu_ids::HISTORY => MenuAction::History("history"),
        menu_ids::STATISTICS => MenuAction::History("statistics"),
        menu_ids::FIND => MenuAction::History("find"),
        menu_ids::EXPORT => MenuAction::History("export"),
        menu_ids::FINISH_SETUP => MenuAction::FinishSetup,
        menu_ids::GITHUB => MenuAction::GitHub,
        menu_ids::AI_ENHANCEMENT_TOGGLE => MenuAction::ToggleEnhancement,
        _ if id.starts_with(menu_ids::MODEL_PREFIX) => {
            MenuAction::SelectModel(id[menu_ids::MODEL_PREFIX.len()..].to_string())
        }
        _ if id.starts_with(menu_ids::PROMPT_PREFIX) => {
            MenuAction::SelectPrompt(id[menu_ids::PROMPT_PREFIX.len()..].to_string())
        }
        _ if id.starts_with(menu_ids::INPUT_SOURCE_PREFIX) => {
            let suffix = &id[menu_ids::INPUT_SOURCE_PREFIX.len()..];
            MenuAction::SelectAudioDevice((suffix != "__default__").then(|| suffix.to_string()))
        }
        _ => MenuAction::Unknown,
    }
}

/// The one handler for the tray menu and the menu bar: tauri hands every
/// listener every menu's events, the desktop shell's own included.
pub(crate) fn handle_menu_event(app: &AppHandle, id: &str) {
    let action = menu_action(id);
    if action != MenuAction::Unknown {
        tracing::info!("Menu item clicked: {}", id);
    }
    match action {
        MenuAction::Shortcut(shortcut_id) => run_shortcut(app, shortcut_id),
        MenuAction::History(command) => crate::menus::show_history(app, command),
        MenuAction::FinishSetup => desktop_shell::settings::open(app, Some("recording")),
        MenuAction::GitHub => {
            if let Err(e) = open::that_detached(env!("CARGO_PKG_REPOSITORY")) {
                tracing::warn!("Failed to open the repository page: {}", e);
            }
        }
        MenuAction::ToggleEnhancement => handle_toggle_enhancement(app),
        MenuAction::SelectModel(model_id) => handle_select_model(app, model_id),
        MenuAction::SelectPrompt(prompt_id) => handle_select_prompt(app, prompt_id),
        MenuAction::SelectAudioDevice(device_id) => handle_select_audio_device(app, device_id),
        MenuAction::Unknown => {}
    }
}

/// Run a menu item through the same dispatcher as its keyboard shortcut.
fn run_shortcut(app: &AppHandle, shortcut_id: &str) {
    crate::shortcuts::manager::dispatch_shortcut_action(
        app,
        shortcut_id,
        crate::shortcuts::manager::Edge::Press,
    );
}

/// Handle audio device selection from the tray submenu
fn handle_select_audio_device(app: &AppHandle, device_id: Option<String>) {
    if let Err(e) = config::patch_config(serde_json::json!({ "audio": { "device_id": device_id } }))
    {
        tracing::error!("Failed to save audio device: {}", e);
        return;
    }
    tracing::info!("Audio device changed via tray to: {:?}", device_id);

    // Notify frontend so the Settings UI stays in sync
    let _ = app.emit("audio-device-changed", &device_id);

    // Rebuild tray menu to update checkmarks
    rebuild_tray_menu(app);
}

/// Handle transcription model selection from the tray submenu.
///
/// Saves config and updates the tray tick immediately, then initialises the
/// transcription backend on a background thread so the menu doesn't freeze
/// (FluidAudio CoreML compilation can take 30-40 s on first use).
fn handle_select_model(app: &AppHandle, model_id: String) {
    let warning = transcription::manifest::get_fallback_manifest()
        .models
        .iter()
        .find(|m| m.id == model_id)
        .and_then(|m| transcription::manifest::to_model_info(m, None).memory_warning);
    let Some(warning) = warning else {
        return select_model(app, model_id);
    };
    let handle = app.clone();
    app.dialog()
        .message(warning)
        .title("This model may be too big")
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom(
            "Use anyway".into(),
            "Cancel".into(),
        ))
        .show(move |confirmed| {
            if confirmed {
                select_model(&handle, model_id);
            } else {
                // The menu ticked the item on click; put the tick back.
                rebuild_tray_menu(&handle);
            }
        });
}

fn select_model(app: &AppHandle, model_id: String) {
    // Save selected model to config
    if let Err(e) = transcription::set_selected_model_id(Some(model_id.clone())) {
        tracing::error!("Failed to save model selection: {}", e);
        return;
    }

    // Notify frontend so the Settings/Model Manager UI stays in sync
    let _ = app.emit("model-changed", &model_id);

    // Rebuild tray menu immediately to show the new tick
    rebuild_tray_menu(app);

    // Re-initialise transcription backend on a background thread
    let app_handle = app.clone();
    std::thread::spawn(move || {
        let manifest = transcription::manifest::get_fallback_manifest();
        if let Some(model) = manifest.models.iter().find(|m| m.id == model_id) {
            let init_result = if model.model_type == "fluidaudio_coreml" {
                transcription::init_fluidaudio_transcription()
            } else {
                let model_dir = transcription::manifest::get_model_directory(&model_id);
                transcription::init_transcription(model_dir.to_string_lossy().to_string())
            };

            match init_result {
                Ok(()) => {
                    tracing::info!("Switched transcription model to: {}", model_id);
                    let _ = app_handle.emit("model-ready", &model_id);
                }
                Err(e) => {
                    tracing::error!("Failed to initialise model '{}': {}", model_id, e);
                    let _ = app_handle.emit("model-init-failed", &model_id);
                }
            }
        }
    });
}

/// Payload for the enhancement-toggled-shortcut event
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct EnhancementToggledShortcutPayload {
    enabled: bool,
    prompt_name: String,
}

/// Handle AI enhancement toggle from the tray submenu
fn handle_toggle_enhancement(app: &AppHandle) {
    match config::get_config() {
        Ok(cfg) => {
            let enabled = !cfg.enhancement.enabled;
            if let Err(e) =
                config::patch_config(serde_json::json!({ "enhancement": { "enabled": enabled } }))
            {
                tracing::error!("Failed to save enhancement toggle: {}", e);
                return;
            }
            tracing::info!("AI enhancement toggled via tray to: {}", enabled);

            // Notify frontend so the Settings UI stays in sync
            let _ = app.emit("enhancement-toggled", enabled);

            // Rebuild tray menu to update the toggle checkmark and prompt item states
            rebuild_tray_menu(app);
        }
        Err(e) => {
            tracing::error!("Failed to read config for enhancement toggle: {}", e);
        }
    }
}

/// Handle AI enhancement toggle from the global shortcut.
///
/// Emits the prompt name with the new state so the History window can toast it,
/// and `tray-rebuild-needed` so it calls `refresh_tray_menu`: this function is
/// runtime-generic and the rebuild needs the concrete Wry handle.
pub fn handle_toggle_enhancement_shortcut<R: tauri::Runtime>(app: &tauri::AppHandle<R>) {
    let cfg = match config::get_config() {
        Ok(c) => c,
        Err(e) => {
            tracing::error!("Failed to read config for enhancement shortcut: {}", e);
            return;
        }
    };

    let new_enabled = !cfg.enhancement.enabled;

    if let Err(e) =
        config::patch_config(serde_json::json!({ "enhancement": { "enabled": new_enabled } }))
    {
        tracing::error!("Failed to save enhancement toggle via shortcut: {}", e);
        return;
    }

    tracing::info!("AI enhancement toggled via shortcut to: {}", new_enabled);

    // Emit the plain boolean event so the Settings UI stays in sync (same as tray path)
    let _ = app.emit("enhancement-toggled", new_enabled);

    // Resolve the current prompt's human name for the toast
    let prompt_name = enhancement::prompts::get_all_prompts()
        .into_iter()
        .find(|p| p.id == cfg.enhancement.prompt_id)
        .map(|p| p.name)
        .unwrap_or_else(|| cfg.enhancement.prompt_id.clone());

    let payload = EnhancementToggledShortcutPayload {
        enabled: new_enabled,
        prompt_name,
    };

    // Notify frontend for the toast
    let _ = app.emit("enhancement-toggled-shortcut", payload);

    let _ = app.emit("tray-rebuild-needed", ());
}

/// Handle prompt selection from the tray submenu
fn handle_select_prompt(app: &AppHandle, prompt_id: String) {
    if let Err(e) =
        config::patch_config(serde_json::json!({ "enhancement": { "prompt_id": prompt_id } }))
    {
        tracing::error!("Failed to save prompt config: {}", e);
        return;
    }
    tracing::info!("Prompt changed via tray to: {:?}", prompt_id);

    // Notify frontend so the Settings UI stays in sync
    let _ = app.emit("prompt-changed", &prompt_id);

    // Rebuild tray menu to update checkmarks
    rebuild_tray_menu(app);
}

// =============================================================================
// Tauri Commands
// =============================================================================

/// Refresh the tray menu (e.g. after permissions change)
#[tauri::command]
pub fn refresh_tray_menu(app: AppHandle) {
    rebuild_tray_menu(&app);
}

/// A prompt name as a menu item: at most 40 characters, counted as characters,
/// not bytes. A byte slice inside a multi-byte character panics, and the panic
/// takes the whole tray down.
fn menu_label(name: &str) -> String {
    if name.chars().count() > 40 {
        format!("{}…", name.chars().take(39).collect::<String>())
    } else {
        name.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bare_modifier_record_key_is_left_off_the_menu() {
        assert_eq!(menu_accelerator("ShiftRight"), None);
        assert_eq!(menu_accelerator("MetaLeft"), None);
        assert_eq!(menu_accelerator(""), None);
        assert_eq!(menu_accelerator("F13"), Some("F13"));
        assert_eq!(
            menu_accelerator("CommandOrControl+Shift+Y"),
            Some("CommandOrControl+Shift+Y")
        );
    }

    #[test]
    fn test_embedded_tray_icons_are_valid_png() {
        // Verify the embedded PNG data can be decoded into RGBA images
        let idle = create_idle_icon();
        assert!(idle.width() > 0, "Idle icon should have non-zero width");
        assert!(idle.height() > 0, "Idle icon should have non-zero height");

        let recording = create_recording_icon();
        assert!(
            recording.width() > 0,
            "Recording icon should have non-zero width"
        );
        assert!(
            recording.height() > 0,
            "Recording icon should have non-zero height"
        );
    }

    #[test]
    fn every_menu_id_reaches_its_action() {
        use shortcut_ids::{COPY_LAST_TRANSCRIPTION, TOGGLE_RECORDING};
        assert_eq!(
            menu_action(menu_ids::TOGGLE_RECORDING),
            MenuAction::Shortcut(TOGGLE_RECORDING)
        );
        assert_eq!(
            menu_action(menu_ids::COPY_LAST),
            MenuAction::Shortcut(COPY_LAST_TRANSCRIPTION)
        );
        for (id, command) in [
            (menu_ids::TRANSCRIBE, "transcribe"),
            (menu_ids::HISTORY, "history"),
            (menu_ids::STATISTICS, "statistics"),
            (menu_ids::FIND, "find"),
            (menu_ids::EXPORT, "export"),
        ] {
            assert_eq!(menu_action(id), MenuAction::History(command));
        }
        assert_eq!(menu_action(menu_ids::FINISH_SETUP), MenuAction::FinishSetup);
        assert_eq!(menu_action(menu_ids::GITHUB), MenuAction::GitHub);
        // The desktop shell handles its own.
        for id in ["desktop-shell.settings", "desktop-shell.quit"] {
            assert_eq!(menu_action(id), MenuAction::Unknown);
        }
        assert_eq!(
            menu_action(menu_ids::AI_ENHANCEMENT_TOGGLE),
            MenuAction::ToggleEnhancement
        );
        assert_eq!(
            menu_action("model::tiny"),
            MenuAction::SelectModel("tiny".into())
        );
        assert_eq!(
            menu_action("prompt::fix-grammar"),
            MenuAction::SelectPrompt("fix-grammar".into())
        );
        assert_eq!(
            menu_action(menu_ids::INPUT_SOURCE_DEFAULT),
            MenuAction::SelectAudioDevice(None)
        );
        assert_eq!(
            menu_action("audio_device::coreaudio:1"),
            MenuAction::SelectAudioDevice(Some("coreaudio:1".into()))
        );
        // The status line and info rows are disabled and must stay inert.
        assert_eq!(menu_action(menu_ids::STATUS), MenuAction::Unknown);
    }
}

#[cfg(test)]
mod label_tests {
    use super::menu_label;

    #[test]
    fn a_long_name_is_cut_on_a_character_boundary() {
        let name = "Résumé ✍️ ".repeat(8);
        let label = menu_label(&name);
        assert_eq!(label.chars().count(), 40);
        assert!(label.ends_with('…'));
        assert_eq!(menu_label("Short"), "Short");
    }
}
