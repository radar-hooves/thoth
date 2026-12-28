//! Thoth - Privacy-first voice transcription
//!
//! Desktop application for macOS, Linux, and Windows.

#[cfg(any(target_os = "macos", target_os = "linux"))]
use tauri::Manager;

use crate::error::Error;

pub mod app_handle;
pub mod audio;
pub mod canonical;
pub mod changelog;
#[cfg(unix)]
mod cli;
pub mod clipboard;
pub mod commands;
pub mod config;
pub mod control_api;
pub mod database;
pub mod dictionary;
mod ducking;
pub mod enhancement;
pub mod error;
pub mod export;
pub mod external_dictionary;
pub mod keyboard_service;
pub mod mcp_server;
pub mod meeting;
pub mod menus;
pub mod mouse_tracker;
pub mod pipeline;
pub mod platform;
pub mod publish;
pub mod recording_indicator;
#[cfg(test)]
mod shared_list_fixtures;
pub mod shortcuts;
pub mod sound;
pub mod storage;
pub mod telemetry_metrics;
pub mod text_insert;
pub mod transcription;
pub mod tray;

/// Register a single shortcut, using keyboard_service for standalone modifiers
fn register_single_shortcut(
    app: &tauri::AppHandle,
    id: &str,
    accelerator: &str,
    description: &str,
) -> Result<(), Error> {
    // Check if this is a standalone modifier shortcut (e.g., ShiftRight)
    if keyboard_service::is_modifier_shortcut(accelerator) {
        // Register with keyboard service
        if keyboard_service::register_modifier_shortcut(id.to_string(), accelerator.to_string()) {
            Ok(())
        } else {
            Err(format!("Failed to register modifier shortcut: {}", accelerator).into())
        }
    } else {
        // Use regular global shortcut system
        shortcuts::register_shortcut(
            app.clone(),
            id.to_string(),
            accelerator.to_string(),
            description.to_string(),
        )
    }
}

/// Re-register all shortcuts from saved config.
///
/// Unregisters everything first, then registers from the current config.
/// Called by the frontend after clearing or resetting a shortcut.
#[tauri::command]
async fn reregister_shortcuts(
    app: tauri::AppHandle,
) -> Result<Vec<shortcuts::ShortcutConflict>, Error> {
    // Unregister everything
    shortcuts::unregister_all_shortcuts(app.clone())?;

    // Re-register from config
    let cfg = config::get_config().map_err(|e| format!("Failed to load config: {}", e))?;
    let failed = register_shortcuts_from_config(&app, &cfg);

    tracing::info!("Re-registered all shortcuts from config");
    Ok(failed)
}

/// Register shortcuts from saved configuration, returning the ones the system
/// refused so the caller can tell the user.
fn register_shortcuts_from_config(
    app: &tauri::AppHandle,
    cfg: &config::Config,
) -> Vec<shortcuts::ShortcutConflict> {
    use shortcuts::manager::shortcut_ids;

    // On Wayland, the actual global-shortcut binding is owned by the XDG portal,
    // set up once here. On X11 this is a no-op and the per-shortcut registration
    // below binds via the Tauri plugin as on macOS.
    #[cfg(target_os = "linux")]
    shortcuts::linux::init_global_shortcuts(app);

    // Collect (id, accelerator, description) tuples for all configured shortcuts
    let shortcuts: Vec<(&str, &str, &str)> = [
        Some((
            shortcut_ids::TOGGLE_RECORDING,
            cfg.shortcuts.toggle_recording.as_str(),
            "Toggle recording",
        )),
        cfg.shortcuts.toggle_recording_alt.as_deref().map(|accel| {
            (
                shortcut_ids::TOGGLE_RECORDING_ALT,
                accel,
                "Toggle recording (alternative)",
            )
        }),
        cfg.shortcuts.copy_last.as_deref().map(|accel| {
            (
                shortcut_ids::COPY_LAST_TRANSCRIPTION,
                accel,
                "Copy last transcription",
            )
        }),
        cfg.shortcuts.toggle_enhancement.as_deref().map(|accel| {
            (
                shortcut_ids::TOGGLE_ENHANCEMENT,
                accel,
                "Toggle AI enhancement",
            )
        }),
        cfg.shortcuts
            .open_history
            .as_deref()
            .map(|accel| (shortcut_ids::OPEN_HISTORY, accel, "Open History")),
        cfg.shortcuts
            .cancel_recording
            .as_deref()
            .map(|accel| (shortcut_ids::CANCEL_RECORDING, accel, "Cancel recording")),
    ]
    .into_iter()
    .flatten()
    .filter(|(_, accel, _)| !accel.is_empty())
    .collect();

    let mut failed = Vec::new();
    for (id, accelerator, description) in shortcuts {
        match register_single_shortcut(app, id, accelerator, description) {
            Ok(()) => tracing::info!("Registered {} shortcut: {}", id, accelerator),
            Err(e) => {
                tracing::warn!("Failed to register {} shortcut: {}", id, e);
                failed.push(shortcuts::conflict::create_conflict(
                    accelerator,
                    id,
                    &e.to_string(),
                ));
            }
        }
    }

    // Start the keyboard service if any modifier shortcuts were registered
    keyboard_service::start_monitoring(app.clone());

    failed
}

/// Installs the `ring` crypto provider as the process-wide rustls default,
/// exactly once. reqwest is configured with `rustls-no-provider` (to avoid
/// aws-lc-sys, whose C build fails under the -march=armv8-a baseline the macOS
/// build sets for whisper.cpp), so a provider must be installed before any
/// reqwest `Client` is built or reqwest panics. Idempotent and safe to call
/// from every client-construction site, including unit tests that never run
/// `run()`.
pub(crate) fn ensure_crypto_provider() {
    use std::sync::Once;
    static INIT: Once = Once::new();
    INIT.call_once(|| {
        // Deprecated for lacking post-quantum suites; aws-lc-rs will not build (above).
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

/// The `tracing` target Thoth's own events and spans use to leave this device.
///
/// `telemetry::init` takes it as the allow-list. Exactly two things reach the
/// exporter:
///
/// - anything Thoth emits with `target: TELEMETRY_TARGET`;
/// - the shared crate's own outbound-HTTP client spans, which it force-allows
///   past this list and which carry the request method, the server host, the
///   server port and the response status — never the URL, path, query or error
///   text — so a call to the user's Ollama or OpenAI-compatible endpoint is
///   visible as a host and a status and nothing more.
///
/// Everything else, including every line that carries transcript text, stays on
/// stderr. The boundary is structural, not a redaction pass, so content cannot
/// leak by mistake.
pub(crate) const TELEMETRY_TARGET: &str = "telemetry";

/// Bridges the plugin's live exporter to Thoth's own config file — the plugin
/// owns the LIVE pipeline; persistence stays each app's own.
struct ConfigTelemetryStore;

impl tauri_plugin_telemetry::TelemetryStore for ConfigTelemetryStore {
    fn load(&self) -> Option<telemetry::Exporter> {
        let cfg = config::get_config().ok()?.telemetry;
        let endpoint = cfg.endpoint.trim();
        if endpoint.is_empty() {
            return None;
        }
        let helper = cfg.headers_helper.trim();
        Some(telemetry::Exporter {
            endpoint: endpoint.to_owned(),
            headers_helper: (!helper.is_empty()).then(|| helper.to_owned()),
        })
    }

    fn save(&self, exporter: Option<telemetry::Exporter>) -> Result<(), String> {
        let (endpoint, headers_helper) = match exporter {
            Some(e) => (e.endpoint, e.headers_helper.unwrap_or_default()),
            None => (String::new(), String::new()),
        };
        config::patch_config(serde_json::json!({
            "telemetry": { "endpoint": endpoint, "headers_helper": headers_helper }
        }))
        .map(|_| ())
        .map_err(|e| e.to_string())
    }
}

/// The process's one outbound HTTP client: `reqwest` under the middleware that
/// opens a client span and carries W3C `traceparent`, so a call to Ollama or an
/// OpenAI-compatible endpoint joins the trace it was made from.
///
/// Built once; a clone shares the underlying connection pool. Per-request
/// timeouts, because the middleware client is built without any.
pub(crate) fn http_client() -> reqwest_middleware::ClientWithMiddleware {
    static CLIENT: std::sync::OnceLock<reqwest_middleware::ClientWithMiddleware> =
        std::sync::OnceLock::new();
    CLIENT.get_or_init(telemetry::http_client).clone()
}

/// The one window of Thoth's own the kit saves and restores; it tracks its
/// settings window itself, and the indicator is placed by Thoth.
fn is_managed_window(label: &str) -> bool {
    label == "history"
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // `thoth toggle` and friends talk to the running app and exit.
    #[cfg(unix)]
    if let Some(code) = cli::run_command() {
        std::process::exit(code);
    }
    ensure_crypto_provider();

    let mut builder = desktop_shell::window::plugins_with(
        tauri::Builder::default(),
        |app| desktop_shell::window::show(app, "history"),
        is_managed_window,
    )
    .plugin(tauri_plugin_global_shortcut::Builder::new().build())
    .plugin(tauri_plugin_dialog::init())
    .plugin(tauri_plugin_fs::init())
    .plugin(tauri_plugin_autostart::init(
        tauri_plugin_autostart::MacosLauncher::LaunchAgent,
        Some(vec!["--autostarted"]),
    ))
    .plugin(tauri_plugin_clipboard_manager::init())
    .plugin(tauri_plugin_process::init())
    .plugin(tauri_plugin_telemetry::init(
        "thoth",
        env!("CARGO_PKG_VERSION"),
        &[TELEMETRY_TARGET],
        ConfigTelemetryStore,
    ));

    // Updater plugin only on desktop platforms (not mobile)
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        builder = builder.plugin(tauri_plugin_updater::Builder::new().build());
    }

    builder
        .on_menu_event(|app, event| tray::handle_menu_event(app, &event.id().0))
        .setup(|app| {
            // `tauri_plugin_telemetry::init` above already ran `telemetry::init`
            // in its own setup hook, managed the `Guard`, and spawned the process
            // sampler. On a machine the fleet does not configure there is no
            // environment to read — a Dock-launched app inherits none — so the
            // saved endpoint from Settings is what points the exporter. Where
            // the environment set one it wins and this is a no-op. Read here,
            // after config is available, and not before: the plugin's own setup
            // hook runs before this one.
            tauri_plugin_telemetry::apply_saved(
                app.handle(),
                tauri_plugin_telemetry::TelemetryStore::load(&ConfigTelemetryStore),
            );

            tracing::info!("Thoth starting");

            let gpu_label = platform::get_gpu_info()
                .map(|g| g.gpu_name.unwrap_or_else(|| g.compiled_backend.clone()))
                .unwrap_or_else(|_| "unknown".to_string());
            tracing::info!(
                target: TELEMETRY_TARGET,
                version = env!("CARGO_PKG_VERSION"),
                os = std::env::consts::OS,
                gpu = %gpu_label,
                "app_start"
            );

            // Own-process RSS/CPU on a slow clock is the plugin's own
            // `sample_process_metrics`, spawned in its setup hook above; this app
            // only adds the curated `model_loaded`/`transcription_complete`
            // samples (`telemetry_metrics::sample`).

            // Store the app handle for the few deep paths that emit user-facing
            // events without a handle of their own (e.g. audio device fallback).
            app_handle::set(app.handle().clone());
            #[cfg(unix)]
            if let Err(e) = config::make_private(&config::data_dir()) {
                tracing::warn!("Could not close the data folder to other users: {e}");
            }
            meeting::detect::sync();
            #[cfg(unix)]
            cli::listen();
            // A crash mid-dictation can leave the sound faded down.
            std::thread::spawn(ducking::restore);

            // First launch: ask for both permissions straight away, one system
            // dialog after the other. This runs BEFORE any audio enumeration:
            // cpal touching CoreAudio would raise the microphone prompt itself,
            // with no completion handler to chain Accessibility onto.
            #[cfg(target_os = "macos")]
            if platform::macos::check_microphone_permission()
                == platform::macos::MicrophoneStatus::NotDetermined
            {
                platform::macos::request_permissions(app.handle().clone());
            }

            // Initialise database early so tray menu queries work immediately
            database::initialise_database().map_err(|e| {
                tracing::error!("Failed to initialise database: {}", e);
                Box::new(e) as Box<dyn std::error::Error>
            })?;
            let history_changed = app.handle().clone();
            database::trash::start_history_expiry(move || {
                let _ = tauri::Emitter::emit(&history_changed, "history-changed", ());
            });

            // Set up the system tray, best-effort: a missing tray icon is
            // cosmetic, and nothing below (shortcuts, transcription warmup)
            // should depend on it existing.
            desktop_shell::guard_tray(|| tray::setup_tray(app));

            // Load config and register shortcuts
            let mut refused = Vec::new();
            if let Ok(cfg) = config::get_config() {
                // The behaviour-shaping settings only — never a dictionary
                // entry, a custom prompt's text, or anything that names a
                // person or place.
                tracing::info!(
                    target: TELEMETRY_TARGET,
                    recording_mode = ?cfg.shortcuts.recording_mode,
                    auto_paste = cfg.transcription.auto_paste,
                    auto_copy = cfg.transcription.auto_copy,
                    enhancement_enabled = cfg.enhancement.enabled,
                    enhancement_backend = %cfg.enhancement.backend,
                    api_enabled = cfg.integrations.api_enabled,
                    mcp_enabled = cfg.integrations.mcp_enabled,
                    publish_enabled = cfg.publish.enabled,
                    "config_loaded"
                );

                // Wire up the enhancement backend before the first pipeline run
                config::apply_enhancement_backend(&cfg.enhancement);

                // Register shortcuts from config
                let app_handle = app.handle().clone();
                refused = register_shortcuts_from_config(&app_handle, &cfg);

                // On Linux/Wayland with no usable typing tool installed, advise
                // the user once so text insertion does not silently fall back
                // to a permission prompt. Which tools count depends on the
                // desktop, so the advisory works that out itself (#110).
                #[cfg(target_os = "linux")]
                text_insert::emit_linux_typing_advisory(&app_handle);

                // Linux: apply the saved window-decoration preference at startup.
                // With decorations off, the custom in-app close button (the
                // WindowControls component) takes over.
                #[cfg(target_os = "linux")]
                if !cfg.general.window_decorations
                    && let Some(window) = app.get_webview_window("history")
                {
                    let _ = window.set_decorations(false);
                    tracing::info!("Window decorations disabled per config");
                }

                if cfg.general.ui_scale != 100
                    && let Some(window) = app.get_webview_window("history")
                {
                    // Clamped so a hand-edited file cannot leave the window unusable.
                    let _ = window.set_zoom(f64::from(cfg.general.ui_scale.clamp(80, 120)) / 100.0);
                }

                // Start the Local Control API if enabled in config. The API and
                // MCP server default on. The bearer token lives in its own
                // reset-proof store (control_api::token_store), generated once
                // and migrated from any legacy config.json token, so it never
                // rotates across reinstalls or config resets.
                if cfg.integrations.api_enabled {
                    let token = control_api::token_store::get_or_create_token();
                    let port = cfg.integrations.api_port;
                    let mcp = cfg.integrations.mcp_enabled;
                    tauri::async_runtime::spawn(async move {
                        if let Err(e) = control_api::start(port, token, mcp).await {
                            tracing::error!("Control API failed to start on launch: {}", e);
                        }
                    });
                }
            }

            // Version bookkeeping, on EVERY platform.
            //
            // Every platform suppresses the release-notes modal on a first
            // launch (#113), which needs the previously run version.
            {
                let current = env!("CARGO_PKG_VERSION").to_string();

                // A genuinely fresh install has no prior version recorded, and
                // this is the only moment that is knowable — the call below
                // overwrites it. Marking the notes seen here is what stops a
                // first launch opening with a changelog for a release the user
                // was never on.
                let fresh_install = config::get_config()
                    .map(|c| c.general.last_run_version.is_none())
                    .unwrap_or(false);
                if fresh_install && let Err(e) = config::record_whats_new_seen(&current) {
                    tracing::warn!("Failed to record initial what's-new version: {}", e);
                }

                // Writes only when the version changed.
                if let Err(e) = config::record_last_run_version(&current) {
                    tracing::error!("Failed to record last-run version: {}", e);
                }
            }

            if let Ok(cfg) = config::get_config() {
                app.handle().set_theme(cfg.general.appearance.theme());
            }

            #[cfg(target_os = "macos")]
            {
                if let Some(window) = app.get_webview_window("history") {
                    desktop_shell::traffic_lights::setup(&window);
                }

                platform::macos::watch_permissions(app.handle().clone());
                platform::macos::track_previous_app();
            }

            // Hide on close, a gone display fitted back: the kit's, for History
            // (it does the same for its settings window).
            desktop_shell::window::setup(app.handle(), "history", false, (760, 480));

            if let Err(e) = menus::bar(app.handle()) {
                tracing::error!("Failed to set the menu bar: {}", e);
            }

            desktop_shell::dock::show(
                app.handle(),
                config::get_config().is_ok_and(|c| c.general.show_in_dock),
            );

            // A first launch has nothing to show in History, so it opens where
            // setup is finished.
            if matches!(database::transcription::count_transcriptions(None), Ok(0))
                && tray::setup_gap().is_some()
            {
                desktop_shell::settings::open(app.handle(), Some("recording"));
            }

            platform::log_permissions();

            // Pre-warm the recording indicator window to eliminate first-show delay.
            // This loads the webview content in the background so it's ready instantly.
            recording_indicator::prewarm_indicator_window(app.handle());

            // Initialise mouse tracker for cursor-following recording indicator
            mouse_tracker::init(app.handle());

            // Pre-warm the transcription model to trigger Metal shader compilation.
            // This runs on a background thread so it doesn't block app startup.
            std::thread::spawn(|| {
                transcription::warmup_transcription();
            });

            // Reclaim the model's memory once the user has stopped dictating.
            // Off unless they set a timeout; the watcher re-reads the config
            // each tick, so it does not need restarting when they do.
            transcription::spawn_idle_unload_watcher();

            // Write the dictionary and canonical terms to the shared WebDAV
            // file when the user turns publishing on. The loop wakes only on a
            // save; a wake with publishing disabled costs one config read and
            // no network.
            publish::spawn_publish_loop();

            // With the external dictionary on, its service is the source of truth
            // for both lists; off, the loop only checks the config each wake.
            external_dictionary::spawn_sync_loop();

            report_startup_faults(app.handle().clone(), refused);

            audio::watch::start();

            // Re-warm the model after wake-from-sleep (CoreML cache eviction)
            #[cfg(target_os = "macos")]
            platform::macos::register_wake_observer();

            Ok(())
        })
        .invoke_handler(tauri_plugin_telemetry::invoke_handler(
            tauri::generate_handler![
                // Commands
                commands::open_url,
                commands::set_show_in_dock,
                commands::get_show_in_dock,
                commands::set_audio_device,
                commands::open_settings,
                commands::paste_target,
                commands::paste_to_previous_app,
                // Platform
                platform::get_permissions,
                platform::request_permissions,
                // Audio
                audio::device::list_audio_devices,
                audio::device::resolve_input_device,
                audio::preview::start_audio_preview,
                audio::preview::stop_audio_preview,
                // Transcription
                transcription::init_transcription,
                transcription::get_model_directory,
                transcription::set_selected_model_id,
                transcription::init_fluidaudio_transcription,
                transcription::apply_live_words,
                transcription::download::check_model_downloaded,
                transcription::download::get_download_progress,
                transcription::download::download_model,
                transcription::download::delete_model,
                transcription::download::reset_download_state,
                transcription::manifest::fetch_model_manifest,
                transcription::manifest::get_manifest_update_time,
                // Enhancement
                enhancement::check_ollama_available,
                enhancement::list_ollama_models,
                enhancement::check_openai_compat_available,
                enhancement::list_openai_compat_models,
                // Prompt Templates
                enhancement::prompts::get_all_prompts,
                enhancement::prompts::save_custom_prompt_cmd,
                enhancement::prompts::delete_custom_prompt_cmd,
                // Database
                database::transcription::list_all_transcriptions,
                database::transcription::delete_transcription_by_id,
                database::transcription::delete_all_transcriptions_cmd,
                database::transcription::get_transcription_stats_cmd,
                database::insights::get_insights,
                database::insights::get_cruft_candidates,
                // Trash / quarantine
                database::trash::quarantine_recordings,
                database::trash::restore_recordings,
                database::trash::purge_trash,
                database::trash::list_trash,
                // Export
                export::export_to_json,
                export::export_to_csv,
                export::export_to_txt,
                // Config
                changelog::whats_new,
                changelog::mark_whats_new_seen,
                config::ipc::get_config,
                config::ipc::get_default_config,
                config::ipc::patch_config,
                config::set_enhancement_api_key,
                // Shortcuts
                reregister_shortcuts,
                // Dictionary
                dictionary::get_dictionary_entries,
                dictionary::add_dictionary_entry,
                dictionary::update_dictionary_entry,
                dictionary::remove_dictionary_entry,
                dictionary::import_dictionary,
                dictionary::export_dictionary,
                // Sound feedback
                sound::play_error_sound,
                sound::are_sounds_enabled,
                sound::set_sounds_enabled,
                sound::get_sound_volume,
                sound::set_sound_volume,
                // Pipeline (full recording -> transcription -> output flow)
                pipeline::pipeline_transcribe_file,
                pipeline::pipeline_retranscribe,
                pipeline::pipeline_cancel,
                pipeline::get_pipeline_state,
                // Recording indicator
                recording_indicator::show_recording_indicator,
                recording_indicator::hide_recording_indicator,
                // Tray
                tray::refresh_tray_menu,
                // Storage management
                storage::get_storage_usage,
                storage::delete_all_recordings,
                storage::delete_fluidaudio_cache,
                storage::delete_all_data,
                // Keyboard service (shortcut capture + modifier monitoring)
                keyboard_service::enter_capture_mode,
                keyboard_service::exit_capture_mode,
                keyboard_service::report_key_event,
                // Meetings
                meeting::meeting_start,
                meeting::meeting_stop,
                meeting::meeting_list,
                meeting::meeting_get,
                meeting::meeting_delete,
                meeting::meeting_images,
                meeting::meeting_add_image,
                meeting::meeting_add_image_file,
                meeting::meeting_delete_image,
                meeting::meeting_save_notes,
                meeting::meeting_folders,
                meeting::meeting_create_folder,
                meeting::meeting_rename,
                meeting::meeting_set_folder,
                meeting::meeting_rename_folder,
                meeting::meeting_model_problem,
                meeting::meeting_status,
                meeting::meeting_note_options,
                meeting::meeting_notes,
                meeting::meeting_generate_notes,
                // Control API
                control_api::get_integrations_status,
                control_api::set_api_enabled,
                control_api::set_mcp_enabled,
                control_api::get_api_token,
                control_api::rotate_api_token,
                // Word-list publishing
                publish::get_publish_status,
                publish::set_publish_password,
                publish::publish_now,
                external_dictionary::get_external_dictionary_status,
                external_dictionary::set_external_dictionary_password,
                external_dictionary::sync_external_dictionary_now,
            ],
        ))
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app, event| {
            // Finalises a meeting's files and ends its pw-record.
            if matches!(event, tauri::RunEvent::Exit)
                && let Err(e) = meeting::stop()
            {
                tracing::error!("Failed to stop the meeting on exit: {}", e);
            }
            if matches!(event, tauri::RunEvent::Exit) {
                ducking::restore();
            }
            desktop_shell::window::on_run_event(app, "history", &event)
        });
}

/// Say once, at startup, what is broken: a damaged word-list file, a refused
/// shortcut.
fn report_startup_faults(app: tauri::AppHandle, refused: Vec<shortcuts::ShortcutConflict>) {
    tauri::async_runtime::spawn(async move {
        // The indicator page has to be loaded to show it.
        tokio::time::sleep(std::time::Duration::from_secs(3)).await;
        let word_list = publish::capture_local().err().map(|fault| {
            let summary = fault.split(" (").next().unwrap_or_default();
            recording_indicator::Notice {
                title: "Word list damaged".to_string(),
                detail: format!("{}.", summary.trim_end_matches('.')),
                cause: Some(fault),
            }
        });
        // A notice replaces the one on screen.
        for notice in [word_list, shortcut_notice(&refused)].into_iter().flatten() {
            recording_indicator::notify(&app, notice);
            let shown = recording_indicator::NOTICE_SECS;
            tokio::time::sleep(std::time::Duration::from_secs(shown)).await;
        }
    });
}

fn shortcut_notice(refused: &[shortcuts::ShortcutConflict]) -> Option<recording_indicator::Notice> {
    let named: Vec<String> = refused
        .iter()
        .map(|c| {
            let key = c.shortcut.replace("CommandOrControl", "Cmd/Ctrl");
            let action = c.shortcut_id.trim_end_matches("_alt").replace('_', " ");
            format!("{key} ({action})")
        })
        .collect();
    let first = refused.first()?;
    Some(recording_indicator::Notice {
        title: "Shortcut not registered".to_string(),
        detail: format!("{} will not work. Change it in Settings.", named.join(", ")),
        cause: Some(first.reason.clone()),
    })
}

#[cfg(test)]
mod tests {
    use super::{is_managed_window, shortcut_notice, shortcuts};

    #[test]
    fn a_refused_shortcut_is_named_by_key_and_action() {
        assert_eq!(shortcut_notice(&[]), None);
        let refused = shortcuts::conflict::create_conflict("F13", "toggle_recording_alt", "in use");
        let notice = shortcut_notice(&[refused]).expect("a notice");
        assert_eq!(
            notice.detail,
            "F13 (toggle recording) will not work. Change it in Settings."
        );
    }

    #[test]
    fn window_state_tracks_history_alone() {
        assert!(is_managed_window("history"));
        for label in ["recording-indicator", "settings"] {
            assert!(!is_managed_window(label));
        }
    }
}
