//! Transcription pipeline orchestration
//!
//! Wires together the complete flow from recording to output:
//! 1. Recording (start/stop via audio module)
//! 2. Transcription (via transcription module)
//! 3. Filtering (dictionary replacements + output filtering)
//! 4. Enhancement (optional AI enhancement via Ollama)
//! 5. Output (clipboard copy and/or paste at cursor)
//! 6. History (save to database)

use crate::TELEMETRY_TARGET;
use crate::canonical;
use crate::clipboard;
use crate::database::{self, DatabaseError};
use crate::enhancement;
use crate::error::Error;
use crate::recording_indicator::{self, Notice};
use crate::transcription;
use crate::transcription::live::Commit;
use crate::tray;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use tauri::{AppHandle, Emitter, Runtime};
use tracing::Instrument;

/// Pipeline execution state
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PipelineState {
    /// Pipeline is idle, ready for recording
    #[default]
    Idle,
    /// Recording audio
    Recording,
    /// Transcribing audio to text
    Transcribing,
    /// Applying dictionary replacements and filtering
    Filtering,
    /// Enhancing text with AI
    Enhancing,
    /// Converting imported audio to 16kHz mono WAV
    Converting,
    /// Outputting result (clipboard/paste)
    Outputting,
    /// Pipeline completed successfully
    Completed,
    /// Pipeline failed with error
    Failed,
}

/// Pipeline configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PipelineConfig {
    /// Whether to apply dictionary replacements
    pub apply_dictionary: bool,
    /// Whether to apply output filtering (formatting, whitespace)
    pub apply_filtering: bool,
    /// Whether to collapse runs of whitespace and trim leading/trailing spaces
    pub normalise_whitespace: bool,
    /// Whether to fix spacing around punctuation marks
    pub cleanup_punctuation: bool,
    /// Whether to capitalise the first word of each sentence
    pub sentence_case: bool,
    /// Whether to apply spoken commands: "new paragraph" / "new line" become
    /// line breaks and "scratch that" drops the sentence before it
    pub voice_formatting_commands: bool,
    /// Set for audio that came from a file: nobody was dictating to Thoth, so
    /// "scratch that" is just words.
    #[serde(default)]
    pub from_file: bool,
    /// The language being dictated. The English-only stages (spoken commands,
    /// numbers, fillers, spelling, phonetic snapping) run for English alone.
    #[serde(default = "english")]
    pub language: String,
    /// Whether the dictation cleanup stage runs
    pub dictation_cleanup: bool,
    /// Whether AI enhancement is enabled
    pub enhancement_enabled: bool,
    /// Ollama model for enhancement
    pub enhancement_model: String,
    /// Enhancement prompt template
    pub enhancement_prompt: String,
    /// Which built-in or custom prompt this is, for telemetry only — never the
    /// template text.
    #[serde(default)]
    pub enhancement_prompt_id: Option<String>,
    /// Whether to auto-copy to clipboard
    pub auto_copy: bool,
    /// Whether to auto-paste at cursor
    pub auto_paste: bool,
    /// Insertion method: "typing" or "paste"
    pub insertion_method: String,
    /// Key combination to send after a successful insertion (#112)
    #[serde(default)]
    pub auto_submit: crate::config::AutoSubmit,
}

/// The [`PipelineConfig`] the user's saved settings describe: the one definition,
/// used by every path that records or transcribes (the record key, the window's
/// buttons, a hands-free auto-stop, a re-transcription, the MCP server and API).
pub(crate) fn effective_pipeline_config() -> Result<PipelineConfig, Error> {
    let cfg = crate::config::get_config()?;
    let t = &cfg.transcription;
    let e = &cfg.enhancement;
    let enhancement_prompt = if e.enabled {
        crate::enhancement::prompts::get_all_prompts()
            .into_iter()
            .find(|p| p.id == e.prompt_id)
            .map(|p| p.template)
            .unwrap_or_else(|| DEFAULT_ENHANCEMENT_PROMPT.to_string())
    } else {
        DEFAULT_ENHANCEMENT_PROMPT.to_string()
    };
    Ok(PipelineConfig {
        apply_dictionary: true,
        apply_filtering: true,
        normalise_whitespace: t.normalise_whitespace,
        cleanup_punctuation: t.cleanup_punctuation,
        sentence_case: t.sentence_case,
        voice_formatting_commands: t.voice_formatting_commands,
        from_file: false,
        language: transcription::language::effective(&t.language, t.model_id.as_deref()),
        dictation_cleanup: t.dictation_cleanup,
        enhancement_enabled: e.enabled,
        enhancement_model: e.model.clone(),
        enhancement_prompt,
        enhancement_prompt_id: e.enabled.then(|| e.prompt_id.clone()),
        auto_copy: t.auto_copy,
        auto_paste: t.auto_paste,
        insertion_method: "paste".to_string(),
        auto_submit: t.auto_submit,
    })
}

/// The config a caller passed, or the user's saved settings when it passed none.
fn config_or_settings(config: Option<PipelineConfig>) -> Result<PipelineConfig, Error> {
    config.map_or_else(effective_pipeline_config, Ok)
}

/// The prompts are written in English, so another language is told to stay.
fn prompt_for(prompt: &str, language: &str) -> String {
    if language == transcription::language::ENGLISH {
        return prompt.to_string();
    }
    format!("Keep the text in its original language; do not translate it.\n\n{prompt}")
}

fn english() -> String {
    transcription::language::ENGLISH.to_string()
}

/// What names the converted copy of an imported file in the recordings folder.
const IMPORT_PREFIX: &str = "thoth_import_";

/// Default enhancement prompt
const DEFAULT_ENHANCEMENT_PROMPT: &str = r#"Fix grammar and punctuation in the following text.
Keep the original meaning and tone. Output only the corrected text, nothing else.

Text: {text}"#;

/// Pipeline execution result
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PipelineResult {
    /// Whether the pipeline completed successfully
    pub success: bool,
    /// Final transcribed text (after all processing)
    pub text: String,
    /// Raw transcription text (before filtering/enhancement)
    pub raw_text: String,
    /// Whether the text was enhanced by AI
    pub is_enhanced: bool,
    /// Duration of the audio in seconds
    pub duration_seconds: Option<f64>,
    /// Path to the audio file
    pub audio_path: Option<String>,
    /// Error message if the pipeline failed
    pub error: Option<String>,
    /// ID of the saved transcription record
    pub transcription_id: Option<String>,
    /// Name of the transcription model used
    pub transcription_model_name: Option<String>,
    /// Time taken to transcribe in seconds
    pub transcription_duration_seconds: Option<f64>,
    /// Name of the enhancement model used
    pub enhancement_model_name: Option<String>,
    /// Time taken for enhancement in seconds
    pub enhancement_duration_seconds: Option<f64>,
}

/// Progress event payload
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PipelineProgress {
    /// Current pipeline state
    pub state: PipelineState,
    /// Progress message for display
    pub message: String,
    /// Audio device name (only present when state is Recording)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_name: Option<String>,
}

/// True only while a capture stream is open (arm → disarm/stop).
/// A new recording is rejected only when this is true.
static PIPELINE_RUNNING: AtomicBool = AtomicBool::new(false);

/// Counts how many detached process_audio tasks are in-flight.
/// Used by get_pipeline_state to distinguish Recording vs Transcribing vs Idle.
static PROCESSING_COUNT: AtomicUsize = AtomicUsize::new(0);

/// The live words session of the recording in progress, when live words are on,
/// and where its words show. Stop cancels the session and hands the output to
/// the final text; cancel drops both. The session never feeds the final text.
static LIVE_SESSION: parking_lot::Mutex<
    Option<(
        transcription::live::LiveSession,
        transcription::live::LiveOutput,
    )>,
> = parking_lot::Mutex::new(None);

/// Cancellation signal for file import operations
static IMPORT_CANCELLED: AtomicBool = AtomicBool::new(false);

/// Error message emitted when transcription produces no text (silent recording).
///
/// Used as a typed sentinel: callers that need to distinguish "nothing was said"
/// from a genuine failure check via [`is_no_speech_error`]. Centralised here so
/// the comparison is never a fragile inline string match.
const NO_SPEECH_ERROR: &str = "Transcription produced no text";

/// Returns true when the pipeline error string indicates a silent recording rather
/// than a genuine failure.
fn is_no_speech_error(e: &str) -> bool {
    e == NO_SPEECH_ERROR
}

/// An empty result from a recording this long or longer is worth a notice.
const EMPTY_NOTICE_MIN_SECS: f64 = 3.0;

/// Deal with a recording that produced no text: one holding speech is kept and
/// listed in History with no words, one without is deleted.
async fn settle_empty_recording<R: Runtime>(app: &AppHandle<R>, audio_path: &str) {
    let duration = get_audio_duration(audio_path);
    let path = PathBuf::from(audio_path);
    // A file that cannot be judged is kept.
    let heard_speech =
        tokio::task::spawn_blocking(move || crate::audio::speech_gate::heard_speech_in(&path))
            .await
            .ok()
            .flatten()
            .unwrap_or(true);
    let long = duration.is_some_and(|secs| secs >= EMPTY_NOTICE_MIN_SECS);
    let notice = |title: &str, detail: &str, cause: Option<String>| Notice {
        title: title.to_string(),
        detail: detail.to_string(),
        cause,
    };

    let notice = if heard_speech {
        tracing::info!("Pipeline: No text from a recording with speech, keeping it");
        tracing::info!(target: TELEMETRY_TARGET, event = "recording_empty_kept", "recording_empty_kept");
        let model = get_transcription_model_name();
        match save_to_history(
            "",
            "",
            duration,
            audio_path,
            false,
            None,
            model.as_deref(),
            None,
            None,
            None,
        ) {
            Ok(_) => long.then(|| {
                notice(
                    "No words came back",
                    "Kept in History. Select it and press Redo.",
                    None,
                )
            }),
            Err(e) => Some(notice(
                "No words came back",
                "The recording could not be added to History.",
                Some(e.to_string()),
            )),
        }
    } else {
        delete_silent_wav(audio_path);
        long.then(|| notice("No speech heard", "Check your microphone.", None))
    };

    if let Some(notice) = notice {
        recording_indicator::notify(app, notice);
    }
}

/// Delete a WAV that holds nothing to transcribe.
fn delete_silent_wav(audio_path: &str) {
    tracing::info!("Pipeline: Silent recording, deleting WAV: {}", audio_path);
    tracing::info!(target: TELEMETRY_TARGET, event = "recording_silent_dropped", "recording_silent_dropped");
    if let Err(e) = std::fs::remove_file(audio_path) {
        tracing::warn!(
            "Pipeline: Failed to delete silent WAV {}: {}",
            audio_path,
            e
        );
    }
}

/// The key that pastes, as the user reads it.
const PASTE_KEY: &str = if cfg!(target_os = "macos") {
    "\u{2318}V"
} else {
    "Ctrl+V"
};

/// How the text failed to reach the cursor.
#[derive(Debug)]
enum InsertFailure {
    Paste(String),
    Typing(String),
    /// The input method did not say whether it inserted.
    Unconfirmed,
}

/// The one notice for a dictation's output and history save, if either failed.
fn output_notice(failure: Option<&InsertFailure>, save_error: Option<&str>) -> Option<Notice> {
    let saved = save_error.is_none();
    let (title, detail, insert_error) = match failure {
        None if saved => return None,
        None => (
            "Not saved to History",
            "This dictation could not be saved.".to_string(),
            None,
        ),
        Some(InsertFailure::Paste(e)) => (
            "Could not paste",
            if saved {
                format!("Press {PASTE_KEY}, or copy your words from History.")
            } else {
                format!("Not in History either. Press {PASTE_KEY} to paste.")
            },
            Some(e.as_str()),
        ),
        Some(InsertFailure::Typing(e)) => (
            "Could not type your words",
            if saved {
                "They are in History.".to_string()
            } else {
                "They could not be saved to History either.".to_string()
            },
            Some(e.as_str()),
        ),
        Some(InsertFailure::Unconfirmed) => (
            "Paste not confirmed",
            format!("If your words are missing, press {PASTE_KEY}."),
            None,
        ),
    };
    let causes: Vec<&str> = [insert_error, save_error].into_iter().flatten().collect();
    Some(Notice {
        title: title.to_string(),
        detail,
        cause: (!causes.is_empty()).then(|| causes.join("; ")),
    })
}

fn report_output<R: Runtime>(
    app: &AppHandle<R>,
    failure: Option<&InsertFailure>,
    save_error: Option<&str>,
) {
    if let Some(notice) = output_notice(failure, save_error) {
        recording_indicator::notify(app, notice);
    }
}

/// Serialises clipboard-save → paste → clipboard-restore across concurrent
/// detached process_audio tasks. Without this, two jobs could race the system
/// clipboard and corrupt the restored content.
static OUTPUT_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Paste `text` at the cursor and put the clipboard back. A failed paste leaves
/// `text` on the clipboard for a manual one. `focus` brings the target forward;
/// it runs once no dictation is being output, so nothing comes between the two.
pub(crate) async fn paste_keeping_clipboard(
    text: String,
    focus: impl Future<Output = Result<(), crate::error::Error>>,
) -> Result<(), crate::error::Error> {
    let _output_guard = OUTPUT_LOCK.lock().await;
    focus.await?;
    let saved = clipboard::SavedClipboard::capture();
    {
        let _marks_held = transcription::live::hold_marks();
        crate::text_insert::insert_text_by_paste(text, None)?;
    }
    if let Some(original) = saved {
        tokio::time::sleep(tokio::time::Duration::from_millis(
            clipboard::RESTORE_DELAY_MS,
        ))
        .await;
        if let Err(e) = original.restore() {
            tracing::warn!("Failed to restore clipboard: {}", e);
        }
    }
    Ok(())
}

/// RAII guard that resets PIPELINE_RUNNING to false on drop.
/// Used for recording capture only (not for processing).
struct PipelineGuard;

impl Drop for PipelineGuard {
    fn drop(&mut self) {
        PIPELINE_RUNNING.store(false, Ordering::SeqCst);
    }
}

/// RAII guard that decrements PROCESSING_COUNT on drop.
/// Ensures PROCESSING_COUNT stays balanced even if process_audio panics.
struct ProcessingGuard;

impl ProcessingGuard {
    fn new() -> Self {
        PROCESSING_COUNT.fetch_add(1, Ordering::SeqCst);
        Self
    }
}

impl Drop for ProcessingGuard {
    fn drop(&mut self) {
        PROCESSING_COUNT.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Start the recording phase of the pipeline
///
/// Emits `pipeline-progress` event with state updates.
/// Also shows the recording indicator overlay and starts audio metering.
pub fn pipeline_start_recording(app: AppHandle) -> Result<String, Error> {
    tauri_plugin_telemetry::traced_sync("pipeline_start_recording", || {
        tracing::info!("Pipeline: pipeline_start_recording called");

        if PIPELINE_RUNNING.swap(true, Ordering::SeqCst) {
            tracing::warn!("Pipeline: Already running, rejecting start request");
            return Err("Pipeline is already running".to_string().into());
        }

        // If the transcription model isn't loaded yet, decide whether we can record.
        // We allow recording during an in-progress background load (the model is
        // usually ready by the time the user stops speaking), but block outright when
        // there is no usable model — either the selected model is not on disk, or a
        // warmup has already proved that nothing (selected or fallback) can load.
        // Otherwise the user records into a void and the pipeline hangs at the
        // transcription stage waiting for a model that will never arrive.
        if !transcription::is_transcription_ready() {
            // A warmup that failed on a model which has already loaded here is a
            // reload that went wrong, not proof that nothing can load (#105): the
            // pipeline retries it rather than refusing to record until a restart.
            let nothing_can_load =
                transcription::warmup_failed() && !transcription::model_has_loaded();
            if nothing_can_load || !transcription::download::check_model_downloaded(None) {
                PIPELINE_RUNNING.store(false, Ordering::SeqCst);
                tracing::warn!("Pipeline: No usable transcription model, blocking recording");
                telemetry::report_error("model_load_failed");
                tracing::warn!(target: TELEMETRY_TARGET, reason = "no_usable_model", "model_load_failure");
                let _ = crate::recording_indicator::hide_recording_indicator(app.clone());
                return Err(
                "No transcription model is ready. Open Settings \u{2192} Speech to download or repair one."
                    .to_string()
                    .into(),
            );
            }
            tracing::info!("Pipeline: Model not loaded yet, starting eager background load");
            std::thread::spawn(|| {
                transcription::warmup_transcription();
            });
        }

        // Emit recording state early so the UI updates before the device opens.
        // Device name will be filled from audio::last_device_name() after start_recording
        // returns; we emit a second progress event with the name then.
        // Emitting the device name later avoids blocking on the ~90ms CoreAudio device-resolution call before the UI updates.
        emit_progress(&app, PipelineState::Recording, "Recording audio...");

        tracing::info!("Pipeline: Calling audio::start_recording");
        let (live, feed) = match transcription::live::start_if_enabled(&app) {
            Some(started) => (Some((started.session, started.output)), Some(started.feed)),
            None => (None, None),
        };
        match crate::audio::start_recording_with(feed) {
            Ok(path) => {
                // After capture has started: selecting the input method must
                // never delay the recording.
                if let Some((_, output)) = &live {
                    output.begin();
                }
                *LIVE_SESSION.lock() = live;
                tracing::info!("Pipeline: Recording started at {}", path);

                // Now that start_recording has resolved (and stored) the device name,
                // emit a follow-up progress event that includes it for the UI.
                let device_name = crate::audio::last_device_name();
                tracing::info!(
                    target: TELEMETRY_TARGET,
                    event = "recording_started",
                    device = %device_name.as_deref().unwrap_or("unknown"),
                    "recording_started"
                );
                emit_progress_with_device(
                    &app,
                    PipelineState::Recording,
                    "Recording audio...",
                    device_name,
                );

                // Emit authoritative state: is_recording() is now true so
                // get_pipeline_state() returns Recording.
                emit_recording_state(&app);

                // Update tray to show recording state
                tray::set_recording_state(&app, true);

                // NOTE: Recording indicator is shown instantly from the shortcut handler
                // (show_indicator_instant) - no need to show it here again.
                // The indicator window is pre-warmed at startup so no JS init wait needed.

                // Start recording metering AFTER the indicator is visible
                if let Err(e) = crate::audio::start_recording_metering(app.clone()) {
                    tracing::warn!("Pipeline: Failed to start recording metering: {}", e);
                }

                // Hands-free (#88): let silence end the recording. Read fresh so a
                // mode change in Settings applies to the very next press.
                if let Ok(config) = crate::config::get_config()
                    && config.shortcuts.recording_mode == crate::config::RecordingMode::HandsFree
                {
                    spawn_hands_free_watcher(app, config.shortcuts.hands_free_silence());
                }

                Ok(path)
            }
            Err(e) => {
                if let Some((session, _)) = live {
                    session.cancel();
                }
                PIPELINE_RUNNING.store(false, Ordering::SeqCst);
                telemetry::report_error_with_cause("audio_capture_failed", &e);
                tracing::warn!(
                    target: TELEMETRY_TARGET,
                    reason = "audio_start_failed",
                    error = %e,
                    "audio_device_failure"
                );
                emit_progress(
                    &app,
                    PipelineState::Failed,
                    &format!("Recording failed: {}", e),
                );
                Err(e)
            }
        }
    })
}

/// Generation counter for hands-free watchers.
///
/// A watcher polls across recordings' lifetimes, so a stale one from an
/// earlier press must never stop a later recording. Each spawn takes the next
/// generation and retires as soon as it is no longer the current one.
static HANDS_FREE_GENERATION: AtomicUsize = AtomicUsize::new(0);

/// How often the hands-free watcher checks the live gate.
///
/// Finer than this buys nothing: the trigger is measured in audio time by the
/// gate, not by how often it is read, so polling only sets how late the stop
/// lands, not how much speech is kept.
const HANDS_FREE_TICK: std::time::Duration = std::time::Duration::from_millis(100);

/// Whether the trailing silence has reached the hands-free timeout.
///
/// `None` means the user has not spoken yet — silence before anyone has
/// started is not a finished utterance, and a recording must never end on it.
fn hands_free_should_stop(silence_ms: Option<u64>, timeout: std::time::Duration) -> bool {
    match silence_ms {
        Some(ms) => ms >= timeout.as_millis() as u64,
        None => false,
    }
}

/// Watch the live speech gate and end the recording once it goes quiet (#88).
///
/// Runs only in `RecordingMode::HandsFree`. The hotkey still stops a recording
/// by hand at any point; this watcher retires the moment capture stops, by
/// whatever route.
fn spawn_hands_free_watcher(app: AppHandle, timeout: std::time::Duration) {
    let generation = HANDS_FREE_GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    tracing::info!(
        "Pipeline: hands-free watcher armed, stopping after {:.1}s of silence",
        timeout.as_secs_f32()
    );

    tauri::async_runtime::spawn(async move {
        let activity = crate::audio::speech_gate::speech_activity();
        loop {
            tokio::time::sleep(HANDS_FREE_TICK).await;

            if generation != HANDS_FREE_GENERATION.load(Ordering::SeqCst) {
                return;
            }
            if !crate::audio::is_recording() {
                // Stopped by hotkey, tray, or cancel. Nothing to do.
                return;
            }
            // The gate publishes from the capture writer thread, which starts
            // fractionally after the recording does. Until it is live its
            // numbers belong to the PREVIOUS recording — `stop` deliberately
            // leaves `heard_speech` set — so they must not be read at all.
            if !activity.is_live() {
                continue;
            }
            if !hands_free_should_stop(activity.silence_ms_after_speech(), timeout) {
                continue;
            }

            tracing::info!(
                target: TELEMETRY_TARGET,
                silence_ms = activity.silence_ms_after_speech().unwrap_or(0),
                "hands_free_auto_stop"
            );
            // Through the toggle with an explicit stop-only intent, not
            // `pipeline_stop_and_process` directly. The watcher and a manual
            // stop can decide in the same instant, and whichever loses used to
            // surface "No recording in progress" as a failure although the
            // recording had stopped correctly. StopOnly answers `Ignored`
            // instead, which is what that moment actually is. The toggle also
            // plays the stop cue, paired with the decision as the hotkey path
            // pairs it.
            match pipeline_toggle_recording(app, None, Some(ToggleIntent::StopOnly)).await {
                Ok(ToggleOutcome::Ignored) => {
                    tracing::debug!("Pipeline: hands-free auto-stop raced a manual stop");
                }
                Ok(_) => {}
                Err(e) => tracing::warn!("Pipeline: hands-free auto-stop failed: {}", e),
            }
            return;
        }
    });
}

/// Stop recording and kick off the transcription pipeline asynchronously.
///
/// Returns immediately after capture has stopped so a new recording can start
/// without waiting for transcription to finish. The actual result is delivered
/// via the `pipeline-complete` event (which the frontend already handles).
///
/// Emits `pipeline-progress` events as each stage completes.
/// Emits `pipeline-complete` when finished with the final result.
/// Hides the recording indicator overlay when recording stops.
///
/// The root of the dictation trace. The detached processing task is attached to
/// this span, so the span stays open until the history write finishes and its
/// duration is the whole turnaround from the stop keypress to the saved
/// transcription — which is what `dictation` names. `recording_seconds` carries
/// how long the user actually spoke, which this span does not cover.
#[tracing::instrument(
    target = TELEMETRY_TARGET,
    name = "dictation",
    skip_all,
    fields(recording_seconds = tracing::field::Empty)
)]
pub async fn pipeline_stop_and_process(
    app: AppHandle,
    config: Option<PipelineConfig>,
) -> Result<(), Error> {
    tracing::info!("Pipeline: stop_and_process called");
    let config = config_or_settings(config)?;

    // Stop recording metering
    crate::audio::stop_recording_metering();

    // Update tray to show idle state
    tray::set_recording_state(&app, false);

    // Hide the recording indicator
    if let Err(e) = crate::recording_indicator::hide_recording_indicator(app.clone()) {
        tracing::warn!("Pipeline: Failed to hide recording indicator: {}", e);
    }

    // The live words end here, never awaited: the final text is the selected
    // model's pass over the saved recording. Their last words stay at the text
    // cursor until that text is ready.
    let live_output = LIVE_SESSION
        .lock()
        .take()
        .map(|(session, output)| {
            drop(session);
            output
        })
        .unwrap_or_default();

    // Stop recording — releases the capture lock so a new recording can start.
    let audio_path = match crate::audio::stop_recording() {
        Ok(path) => path,
        Err(e) => {
            emit_progress(
                &app,
                PipelineState::Failed,
                &format!("Stop recording failed: {}", e),
            );
            // Release capture flag so the next start is not blocked.
            PIPELINE_RUNNING.store(false, Ordering::SeqCst);
            return Err(e);
        }
    };

    // Capture has stopped — release PIPELINE_RUNNING so a new recording can start
    // immediately while this task processes.
    PIPELINE_RUNNING.store(false, Ordering::SeqCst);

    // Recording duration from the WAV header; 0.0 if unavailable.
    let rec_duration = get_audio_duration(&audio_path).unwrap_or(0.0);
    tracing::Span::current().record("recording_seconds", rec_duration);
    tracing::info!(
        target: TELEMETRY_TARGET,
        duration_seconds = rec_duration,
        "recording_stopped"
    );

    tracing::info!(
        "Pipeline: Recording stopped, spawning detached process task for {}",
        audio_path
    );

    // Emit authoritative state: capture ended and processing is starting.
    // We emit Transcribing directly here rather than calling get_pipeline_state()
    // because the ProcessingGuard is not yet acquired (it runs inside the spawned
    // task), so get_pipeline_state() would incorrectly return Idle at this point.
    if let Err(e) = app.emit("recording-state", PipelineState::Transcribing) {
        tracing::warn!("Failed to emit recording-state (stop): {}", e);
    }

    // Detach processing: transcription, filtering, enhancement, output and history
    // run in a separate task. PROCESSING_COUNT tracks in-flight tasks so
    // get_pipeline_state can report Transcribing when appropriate.
    tokio::spawn(
        async move {
            // Run processing under the guard in an inner scope so PROCESSING_COUNT
            // is decremented BEFORE we emit the final authoritative state. Otherwise
            // get_pipeline_state() would still see the guard alive and report
            // Transcribing, leaving the UI stuck on "Processing" forever.
            let result = {
                let _processing_guard = ProcessingGuard::new();
                process_audio(&app, &audio_path, &config, &live_output).await
            };
            match &result {
                Ok(r) => {
                    tracing::info!("Pipeline: Emitting pipeline-complete event");
                    if let Err(e) = app.emit("pipeline-complete", r) {
                        tracing::error!("Pipeline: Failed to emit pipeline-complete: {}", e);
                    }
                }
                Err(e) if is_no_speech_error(e) => {
                    settle_empty_recording(&app, &audio_path).await;
                }
                Err(e) => {
                    tracing::error!("Pipeline: Processing failed: {}", e);
                    emit_progress(&app, PipelineState::Failed, e);
                }
            }
            // Emit authoritative state after the guard has dropped. get_pipeline_state()
            // returns Recording if a new clip started while this task ran, so this can
            // never clobber an active recording with Idle.
            emit_recording_state(&app);
        }
        .instrument(tracing::Span::current()),
    );

    Ok(())
}

/// Cancel the current pipeline execution
#[tauri::command]
pub async fn pipeline_cancel(app: AppHandle) -> Result<(), Error> {
    tauri_plugin_telemetry::traced("pipeline_cancel", async move {
        if !PIPELINE_RUNNING.load(Ordering::SeqCst) {
            return Ok(()); // Nothing to cancel
        }

        // Stop recording metering and hide indicator
        crate::audio::stop_recording_metering();
        if let Err(e) = crate::recording_indicator::hide_recording_indicator(app.clone()) {
            tracing::warn!(
                "Pipeline: Failed to hide recording indicator on cancel: {}",
                e
            );
        }

        // Signal cancellation for file import operations
        IMPORT_CANCELLED.store(true, Ordering::SeqCst);

        // Stop recording if in progress
        if crate::audio::is_recording() {
            let _ = crate::audio::stop_recording();
        }
        drop(LIVE_SESSION.lock().take());

        // Reset tray state
        tray::set_recording_state(&app, false);

        PIPELINE_RUNNING.store(false, Ordering::SeqCst);
        emit_progress(&app, PipelineState::Idle, "Pipeline cancelled");
        emit_recording_state(&app);
        app.emit("pipeline-cancelled", ()).ok();

        tracing::info!("Pipeline: Cancelled");
        Ok(())
    })
    .await
}

/// Get the current pipeline state
#[tauri::command]
pub fn get_pipeline_state() -> PipelineState {
    tauri_plugin_telemetry::traced_sync_value("get_pipeline_state", || {
        {
            if crate::audio::is_recording() {
                PipelineState::Recording
            } else if PROCESSING_COUNT.load(Ordering::SeqCst) > 0 {
                // Capture has stopped but at least one detached process_audio task is running.
                PipelineState::Transcribing
            } else {
                PipelineState::Idle
            }
        }
    })
}

/// Run the synchronous, panic-prone post-transcription text transforms under
/// a catch boundary, so a panic (e.g. the phonetic matcher over arbitrary
/// decoded text) becomes a recoverable error instead of aborting the app.
///
/// `AssertUnwindSafe` is sound here: the wrapped transforms take only read
/// locks (`parking_lot`, which does not poison on panic) over read-only shared
/// data, and the caught panic is discarded rather than resumed, so no later
/// observer can witness a half-updated state. Do not add a write path inside
/// the wrapped closure without revisiting this.
fn catch_post_processing<F: FnOnce() -> String>(f: F) -> Result<String, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).map_err(|payload| {
        let detail = payload
            .downcast_ref::<&str>()
            .map(|s| (*s).to_string())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "unknown panic".to_string());
        format!("Text post-processing failed: {detail}")
    })
}

/// Apply the text stages that follow ASR: output filters, the personal
/// dictionary, and canonical replacements.
///
/// Shared by the live dictation path ([`run_transcription_pipeline`]) and by
/// MCP/HTTP file transcription, so the two cannot drift apart. They used to:
/// file transcription returned raw ASR text and skipped all of this, which
/// mangled exactly the vocabulary the dictionary exists to fix (#118).
///
/// AI enhancement is deliberately not included. It is the one stage that
/// rewrites content rather than normalising it, it is slow, and it needs a
/// loaded Ollama model, so it stays opt-in on the interactive path where a
/// human is watching the result.
pub(crate) fn apply_text_post_processing(
    text: String,
    config: &PipelineConfig,
) -> Result<String, String> {
    // Not a stage: `<unk>` is a model artefact, so no setting may let it through.
    let text = transcription::filter::repair_ampersands(&text);
    if !config.apply_filtering && !config.apply_dictionary {
        return Ok(text);
    }

    let apply_filtering = config.apply_filtering;
    let apply_dictionary = config.apply_dictionary;
    let english = config.language == transcription::language::ENGLISH;
    let filter_opts = if apply_filtering {
        Some(transcription::FilterOptions {
            normalise_whitespace: config.normalise_whitespace,
            cleanup_punctuation: config.cleanup_punctuation,
            sentence_case: config.sentence_case,
            voice_formatting_commands: config.voice_formatting_commands && english,
            scratch_that: !config.from_file,
            dictation_cleanup: config.dictation_cleanup && english,
            // The dictionary is applied separately below, gated by
            // config.apply_dictionary. Disable it inside the filter so it
            // runs exactly once and honours the user's dictionary setting
            // (FilterOptions::default() would otherwise turn it on here and
            // apply it a second time, ignoring config.apply_dictionary).
            apply_dictionary: false,
        })
    } else {
        None
    };

    catch_post_processing(move || {
        let mut t = text;
        if apply_filtering {
            t = transcription::filter_transcription(t, filter_opts);
            tracing::debug!("Post-processing: after filtering: {} chars", t.len());
        }
        if apply_dictionary {
            t = canonical::apply_installed_list(&t, english);
            tracing::debug!("Post-processing: after word list: {} chars", t.len());
        }
        t
    })
}

/// Output of the core transcription pipeline (transcribe + filter + enhance).
///
/// Shared by [`process_audio`] (recordings/imports) and [`pipeline_retranscribe`].
struct TranscriptionPipelineOutput {
    text: String,
    raw_text: String,
    is_enhanced: bool,
    transcription_model_name: Option<String>,
    transcription_duration_seconds: f64,
    enhancement_model_name: Option<String>,
    enhancement_duration_seconds: Option<f64>,
}

/// Core pipeline: wait for model, transcribe audio, apply filters, optionally enhance.
///
/// Does NOT handle output (clipboard/paste), saving to history, or tray updates;
/// callers are responsible for those steps.
async fn run_transcription_pipeline(
    app: &AppHandle,
    audio_path: &str,
    config: &PipelineConfig,
) -> Result<TranscriptionPipelineOutput, String> {
    let transcription_model_name = get_transcription_model_name();

    // 1. Transcribe (with timing)
    // Wait for the model to finish loading if eager background load is in progress.
    tracing::info!("Pipeline: Starting transcription of {}", audio_path);
    if !transcription::is_transcription_ready() {
        emit_progress(
            app,
            PipelineState::Transcribing,
            "Loading transcription model...",
        );
        // Nothing else will load it from here. `pipeline_start_recording` only
        // starts a warmup when the model was already missing when recording
        // began, and the idle unload (#105) can drop it after that check — so
        // without this the user waits out the full 60 s and is told the model
        // failed to load. Warmup is idempotent and serialised, so this is a
        // no-op when a load is already in flight.
        std::thread::spawn(|| {
            transcription::warmup_transcription();
        });

        let wait_start = std::time::Instant::now();
        let deadline = wait_start + std::time::Duration::from_secs(60);
        while !transcription::is_transcription_ready() {
            // Bail the moment the background warmup reports it could load nothing,
            // instead of waiting out the full 60 s on a model that will never load.
            if transcription::warmup_failed() {
                telemetry::report_error("model_load_failed");
                tracing::warn!(
                    target: TELEMETRY_TARGET,
                    reason = "warmup_failed",
                    wait_seconds = wait_start.elapsed().as_secs_f64(),
                    "model_load_failure"
                );
                return Err(
                    "No transcription model is ready. Open Settings \u{2192} Speech to download or repair one."
                        .to_string(),
                );
            }
            if std::time::Instant::now() > deadline {
                telemetry::report_error("model_load_failed");
                tracing::warn!(
                    target: TELEMETRY_TARGET,
                    reason = "load_timeout_60s",
                    wait_seconds = wait_start.elapsed().as_secs_f64(),
                    "model_load_failure"
                );
                return Err("Transcription model failed to load within 60 seconds".to_string());
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        tracing::info!("Pipeline: Model loaded, proceeding with transcription");
        tracing::info!(
            target: TELEMETRY_TARGET,
            wait_seconds = wait_start.elapsed().as_secs_f64(),
            "model_load_wait"
        );
    }
    emit_progress(app, PipelineState::Transcribing, "Transcribing audio...");
    let transcription_start = std::time::Instant::now();
    // transcribe_file is CPU-bound (whisper/sherpa inference). Running it on a
    // dedicated blocking thread avoids starving the shared async worker pool,
    // which matters now that process_audio runs as a detached task.
    let audio_path_owned = audio_path.to_string();
    // spawn_blocking runs off the async context, so the span is carried across
    // by hand; without this the transcription span has no parent.
    let transcribe_span = tracing::info_span!(
        target: TELEMETRY_TARGET,
        "transcription",
        engine = %transcription_model_name.as_deref().unwrap_or("unknown"),
    );
    let raw_text = tokio::task::spawn_blocking(move || {
        transcribe_span.in_scope(|| transcription::transcribe_file(audio_path_owned))
    })
    .await
    .map_err(|e| {
        telemetry::report_error_with_cause("transcription_failed", &e);
        tracing::error!(target: TELEMETRY_TARGET, error = %e, "transcription_failed");
        format!("Transcription task panicked: {}", e)
    })?
    .map_err(|e| {
        telemetry::report_error_with_cause("transcription_failed", &e);
        tracing::error!(target: TELEMETRY_TARGET, error = %e, "transcription_failed");
        e.to_string()
    })?;
    let transcription_duration_seconds = transcription_start.elapsed().as_secs_f64();

    tracing::info!(
        "Pipeline: Transcription took {:.2}s",
        transcription_duration_seconds
    );

    if raw_text.trim().is_empty() {
        tracing::warn!("Pipeline: Transcription produced no text");
        return Err(NO_SPEECH_ERROR.to_string());
    }

    // Content-free telemetry — no transcript text, only metrics.
    {
        // audio_path is a WAV file path, not a number; parse::<f64>() always
        // fails and was dead code. Use get_audio_duration directly.
        let audio_secs = get_audio_duration(audio_path);
        let speed_factor = match audio_secs {
            Some(secs) if transcription_duration_seconds > 0.0 => {
                secs / transcription_duration_seconds
            }
            _ => 0.0,
        };
        let model_label = transcription_model_name.as_deref().unwrap_or("unknown");
        tracing::info!(
            target: TELEMETRY_TARGET,
            backend = %model_label,
            audio_seconds = audio_secs.unwrap_or(0.0),
            processing_seconds = transcription_duration_seconds,
            speed_factor = speed_factor,
            char_count = raw_text.chars().count(),
            word_count = raw_text.split_whitespace().count(),
            "transcription_complete"
        );
    }
    crate::telemetry_metrics::sample("transcription_complete");

    tracing::info!("Pipeline: Transcribed {} characters", raw_text.len());

    // 2. Apply filtering
    let mut text = raw_text.clone();

    if config.apply_filtering || config.apply_dictionary {
        tracing::info!(
            "Pipeline: Applying filters (filtering={}, dictionary={})",
            config.apply_filtering,
            config.apply_dictionary
        );
        emit_progress(app, PipelineState::Filtering, "Applying filters...");

        text = apply_text_post_processing(text, config)?;

        tracing::info!("Pipeline: Filtered text to {} characters", text.len());
    }

    // 3. AI Enhancement (optional, with timing)
    let mut enhancement_model_name: Option<String> = None;
    let mut enhancement_duration_seconds: Option<f64> = None;

    // Blank means everything was scratched: there is nothing to enhance.
    let is_enhanced = if config.enhancement_enabled
        && !config.enhancement_model.is_empty()
        && !text.trim().is_empty()
    {
        emit_progress(app, PipelineState::Enhancing, "Enhancing with AI...");

        let enhancement_start = std::time::Instant::now();
        match enhancement::enhance_text(
            text.clone(),
            config.enhancement_model.clone(),
            prompt_for(&config.enhancement_prompt, &config.language),
        )
        .await
        {
            Ok(enhanced) => {
                let elapsed = enhancement_start.elapsed().as_secs_f64();
                text = enhanced;
                enhancement_model_name = Some(config.enhancement_model.clone());
                enhancement_duration_seconds = Some(elapsed);
                tracing::info!(
                    "Pipeline: Enhanced text to {} characters in {:.2}s",
                    text.len(),
                    elapsed
                );
                // The prompt ID names which prompt ran, never its text — the
                // template itself stays out of telemetry.
                tracing::info!(
                    target: TELEMETRY_TARGET,
                    model = %config.enhancement_model,
                    prompt_id = %config.enhancement_prompt_id.as_deref().unwrap_or("unknown"),
                    duration_seconds = elapsed,
                    ok = true,
                    "enhancement_complete"
                );
                true
            }
            Err(e) => {
                tracing::warn!("Pipeline: Enhancement failed, using original text: {}", e);
                telemetry::report_error_with_cause("enhancement_discarded", &e);
                tracing::warn!(
                    target: TELEMETRY_TARGET,
                    model = %config.enhancement_model,
                    prompt_id = %config.enhancement_prompt_id.as_deref().unwrap_or("unknown"),
                    error = %e,
                    ok = false,
                    "enhancement_complete"
                );

                // Only these two outcomes are a deliberate decision worth
                // telling the user about; a network or model error already
                // logs and falls back without one, on the same footing as
                // any other transient failure this pipeline absorbs.
                let e_str = e.to_string();
                if e_str == enhancement::ENHANCEMENT_SKIPPED_TOO_LONG
                    || e_str == enhancement::ENHANCEMENT_OUTPUT_IMPLAUSIBLE
                {
                    let advisory = format!("Pasted without AI enhancement: {e_str}");
                    if let Err(emit_err) = app.emit("enhancement-skipped", advisory) {
                        tracing::warn!("Failed to emit enhancement-skipped event: {emit_err}");
                    }
                }

                false
            }
        }
    } else {
        false
    };

    Ok(TranscriptionPipelineOutput {
        text,
        raw_text,
        is_enhanced,
        transcription_model_name,
        transcription_duration_seconds,
        enhancement_model_name,
        enhancement_duration_seconds,
    })
}

/// Process audio through the transcription pipeline
#[tracing::instrument(
    target = TELEMETRY_TARGET,
    name = "process_audio",
    skip_all,
    fields(
        audio_seconds = tracing::field::Empty,
        char_count = tracing::field::Empty,
        enhanced = tracing::field::Empty,
        insertion_method = tracing::field::Empty,
        insertion_ok = tracing::field::Empty,
        ok = tracing::field::Empty,
    )
)]
async fn process_audio(
    app: &AppHandle,
    audio_path: &str,
    config: &PipelineConfig,
    live_output: &transcription::live::LiveOutput,
) -> Result<PipelineResult, String> {
    let duration_seconds = get_audio_duration(audio_path);
    let span = tracing::Span::current();
    span.record("audio_seconds", duration_seconds.unwrap_or(0.0));

    // Run core transcription pipeline (transcribe + filter + enhance)
    let output = match run_transcription_pipeline(app, audio_path, config).await {
        Ok(output) => output,
        Err(e) => {
            span.record("ok", false);
            return Err(e);
        }
    };
    span.record("char_count", output.text.chars().count());
    span.record("enhanced", output.is_enhanced);
    span.record("ok", true);

    // 4. Output (clipboard/paste)
    // The filtered text already carries any spoken-command line breaks (applied
    // in OutputFilter so history and the pasted text stay consistent).
    let mut failure: Option<InsertFailure> = None;

    // Nothing to insert when the whole dictation was scratched: skip commit,
    // copy, paste and submit, but still save to History below.
    if let Some(output_text) = text_to_insert(&output.text) {
        tracing::info!(
            "Pipeline: Starting output (copy={}, paste={})",
            config.auto_copy,
            config.auto_paste
        );
        emit_progress(app, PipelineState::Outputting, "Outputting text...");

        // Serialise clipboard-save → paste → clipboard-restore across concurrent
        // detached process_audio tasks. Without this, two overlapping recordings
        // can race the system clipboard and corrupt the restored content.
        {
            let _output_guard = OUTPUT_LOCK.lock().await;

            // With live words on, the provisional words are marked at the cursor
            // and the input method replaces them with the final text: no paste, so
            // no clipboard to save or restore. When it refuses, the paste route
            // follows. When it does not answer in time it may have inserted already,
            // so nothing is inserted again: the text is left on the clipboard.
            let committed = if config.auto_paste {
                live_output.commit(&output_text).await
            } else {
                Commit::Refused
            };
            let inserted_by_input_method = committed == Commit::Inserted;
            let input_method_unsure = committed == Commit::Unknown;
            let paste_by_clipboard = config.auto_paste && committed == Commit::Refused;
            let uses_clipboard_paste = paste_by_clipboard && config.insertion_method != "typing";

            // Save the user's original clipboard BEFORE any modification.
            // This must happen before copy_transcription or insert_text_by_paste,
            // both of which overwrite the clipboard.
            // Captures an image when there is no text, so a screenshot on the
            // clipboard survives a dictation paste rather than being destroyed (#101).
            let saved_clipboard = if uses_clipboard_paste {
                clipboard::SavedClipboard::capture()
            } else {
                None
            };

            if config.auto_copy {
                tracing::debug!("Pipeline: Copying to clipboard...");
                if let Err(e) = clipboard::copy_transcription(app, &output_text) {
                    tracing::warn!("Pipeline: Failed to copy to clipboard: {}", e);
                } else {
                    tracing::debug!("Pipeline: Copied to clipboard successfully");
                }
            }

            if inserted_by_input_method {
                tracing::info!(
                    target: TELEMETRY_TARGET,
                    method = "input_method",
                    ok = true,
                    "insertion_complete"
                );
                if let Err(e) = crate::text_insert::send_auto_submit(config.auto_submit) {
                    tracing::warn!("Pipeline: Failed to send auto-submit key: {}", e);
                }
                span.record("insertion_method", "input_method");
                span.record("insertion_ok", true);
            } else if input_method_unsure {
                tracing::warn!("Pipeline: Input method did not confirm the insertion; not pasting");
                telemetry::report_error("insertion_failed");
                tracing::warn!(
                    target: TELEMETRY_TARGET,
                    method = "input_method",
                    ok = false,
                    "insertion_complete"
                );
                failure = Some(InsertFailure::Unconfirmed);
                if let Err(e) = clipboard::copy_transcription(app, &output_text) {
                    tracing::warn!("Pipeline: Failed to copy to clipboard: {}", e);
                }
                span.record("insertion_method", "input_method");
                span.record("insertion_ok", false);
            } else if config.auto_paste {
                tracing::debug!("Pipeline: Pasting text...");
                // The paste writes into the field a later dictation may be marking
                // words in: those words step aside until it has landed.
                let _marks_held = transcription::live::hold_marks();
                tokio::time::sleep(tokio::time::Duration::from_millis(50)).await;

                let insert_result = if config.insertion_method == "typing" {
                    crate::text_insert::insert_text_by_typing(output_text, None, None)
                } else {
                    crate::text_insert::insert_text_by_paste(output_text, None)
                };

                if let Err(e) = insert_result {
                    tracing::warn!("Pipeline: Failed to insert text: {}", e);
                    telemetry::report_error_with_cause("insertion_failed", &e);
                    tracing::warn!(
                        target: TELEMETRY_TARGET,
                        method = %config.insertion_method,
                        error = %e,
                        ok = false,
                        "insertion_complete"
                    );
                    // The transcription itself succeeded and is still saved to
                    // history, so this is deliberately not a `PipelineState::Failed`.
                    failure = Some(if config.insertion_method == "typing" {
                        InsertFailure::Typing(e.to_string())
                    } else {
                        InsertFailure::Paste(e.to_string())
                    });
                } else {
                    tracing::debug!("Pipeline: Pasted text successfully");
                    tracing::info!(
                        target: TELEMETRY_TARGET,
                        method = %config.insertion_method,
                        ok = true,
                        "insertion_complete"
                    );

                    // Only after a confirmed insertion (#112). Submitting on a failed
                    // paste would send an empty or half-written message, which is
                    // worse than not submitting at all.
                    if let Err(e) = crate::text_insert::send_auto_submit(config.auto_submit) {
                        tracing::warn!("Pipeline: Failed to send auto-submit key: {}", e);
                    }
                }
                span.record("insertion_method", config.insertion_method.as_str());
                span.record("insertion_ok", failure.is_none());
            }

            // Restore the user's original clipboard after paste completes.
            // Uses the configurable restore delay from clipboard settings to give
            // the target application time to process the paste before we overwrite
            // the clipboard again.
            //
            // Skipped when insertion failed. The transcription is on the clipboard
            // at this point (the paste route put it there) but never reached the
            // cursor, so restoring would overwrite it with the pre-recording
            // content and leave the user with neither the pasted text nor anything
            // to paste manually — the transcription would only be recoverable from
            // history. Keeping it on the clipboard makes a failed auto-paste
            // recoverable with a manual paste, at the cost of not restoring the
            // previous clipboard in that one case; the notice below says so.
            if failure.is_some() {
                tracing::warn!(
                    "Pipeline: Skipping clipboard restore — text insertion failed; leaving the \
                 transcription on the clipboard so it can be pasted manually"
                );
            } else if let Some(original) = saved_clipboard {
                let restore_delay = clipboard::RESTORE_DELAY_MS;
                tracing::debug!("Pipeline: Restoring clipboard in {}ms", restore_delay);
                tokio::time::sleep(tokio::time::Duration::from_millis(restore_delay)).await;
                let what = original.describe();
                match original.restore() {
                    Ok(()) => tracing::debug!("Pipeline: Clipboard restored ({what})"),
                    Err(e) => tracing::warn!("Pipeline: Failed to restore clipboard: {}", e),
                }
            }
        } // OUTPUT_LOCK released
    }

    // 5. Save to history
    tracing::info!("Pipeline: Saving to history...");
    let saved = save_to_history(
        &output.text,
        &output.raw_text,
        duration_seconds,
        audio_path,
        output.is_enhanced,
        if output.is_enhanced {
            Some(&config.enhancement_prompt)
        } else {
            None
        },
        output.transcription_model_name.as_deref(),
        Some(output.transcription_duration_seconds),
        output.enhancement_model_name.as_deref(),
        output.enhancement_duration_seconds,
    );
    let save_error = saved.as_ref().err().map(ToString::to_string);
    let transcription_id = saved.ok();
    report_output(app, failure.as_ref(), save_error.as_deref());

    // Update tray with latest transcription; a blank one leaves it as it was
    if !output.text.trim().is_empty() {
        tray::set_last_transcription(app, Some(output.text.clone()));
    }

    tracing::info!("Pipeline: Processing complete, emitting Completed state");
    emit_progress(app, PipelineState::Completed, "Done");

    Ok(PipelineResult {
        success: true,
        text: output.text,
        raw_text: output.raw_text,
        is_enhanced: output.is_enhanced,
        duration_seconds,
        audio_path: Some(audio_path.to_string()),
        error: None,
        transcription_id,
        transcription_model_name: output.transcription_model_name,
        transcription_duration_seconds: Some(output.transcription_duration_seconds),
        enhancement_model_name: output.enhancement_model_name,
        enhancement_duration_seconds: output.enhancement_duration_seconds,
    })
}

/// What to insert at the cursor for `text`, or `None` when it is blank.
///
/// Ensures consecutive transcriptions don't run together: add a sentence-ending
/// period if the text has no trailing punctuation, then always a trailing space
/// so that the next paste doesn't glue directly onto this one.
///
/// Examples:
///   "Hello world"  → "Hello world. "
///   "Hello world." → "Hello world. "
///   "Hello world," → "Hello world, "
fn text_to_insert(text: &str) -> Option<String> {
    let last = text.trim_end().chars().last()?;
    let mut out = text.to_string();
    if !last.is_ascii_punctuation() {
        out = out.trim_end().to_string();
        out.push('.');
    }
    out.push(' ');
    Some(out)
}

/// What to keep in `raw_text`: the ASR's own words, whenever anything downstream
/// changed them.
///
/// This used to be stored only when AI enhancement ran, which left the output
/// filters, the personal dictionary and the canonical snapper with no record of
/// what they were handed. A correction that fires wrongly is then
/// indistinguishable from a mis-hearing — the canonical snapper spent months
/// deleting the word after a term (`4c58459`) and nothing in the history could
/// have shown it. Storing it only when it differs keeps the column meaning
/// "something rewrote this", so an untouched dictation costs nothing.
fn stored_raw_text(text: &str, raw_text: &str) -> Option<String> {
    (text != raw_text).then(|| raw_text.to_string())
}

/// Save transcription to history database
#[allow(clippy::too_many_arguments)]
fn save_to_history(
    text: &str,
    raw_text: &str,
    duration_seconds: Option<f64>,
    audio_path: &str,
    is_enhanced: bool,
    enhancement_prompt: Option<&str>,
    transcription_model_name: Option<&str>,
    transcription_duration_seconds: Option<f64>,
    enhancement_model_name: Option<&str>,
    enhancement_duration_seconds: Option<f64>,
) -> Result<String, DatabaseError> {
    let transcription = database::transcription::Transcription::with_details(
        text.to_string(),
        stored_raw_text(text, raw_text),
        duration_seconds,
        Some(audio_path.to_string()),
        is_enhanced,
        enhancement_prompt.map(|s| s.to_string()),
        transcription_model_name.map(|s| s.to_string()),
        transcription_duration_seconds,
        enhancement_model_name.map(|s| s.to_string()),
        enhancement_duration_seconds,
    );

    database::transcription::create_transcription(&transcription)
        .inspect_err(|e| tracing::warn!("Pipeline: Failed to save transcription: {}", e))?;
    tracing::info!("Pipeline: Saved transcription {}", transcription.id);
    Ok(transcription.id)
}

/// Get the name of the currently active transcription model.
fn get_transcription_model_name() -> Option<String> {
    // Try to get the selected model ID from config
    let model_id = crate::config::get_config()
        .ok()
        .and_then(|c| c.transcription.model_id.clone());

    // Fall back to backend name if no model ID configured
    model_id.or_else(transcription::get_transcription_backend)
}

/// Duration of a WAV file in seconds, or `None` if it cannot be read.
fn get_audio_duration(audio_path: &str) -> Option<f64> {
    crate::audio::wav::duration_secs(std::path::Path::new(audio_path))
}

/// Transcribe an imported audio file through the full pipeline.
///
/// Decodes the input file (anything `audio::decode` accepts) to 16kHz mono WAV,
/// then runs the standard transcription pipeline (transcribe → filter → enhance → save).
/// Does NOT auto-copy or auto-paste (the user is already in the app).
#[tauri::command]
pub async fn pipeline_transcribe_file(
    app: AppHandle,
    file_path: String,
    config: Option<PipelineConfig>,
) -> Result<PipelineResult, Error> {
    tauri_plugin_telemetry::traced("pipeline_transcribe_file", async move {
        tracing::info!("Pipeline: transcribe_file called for {}", file_path);

        if PIPELINE_RUNNING.swap(true, Ordering::SeqCst) {
            return Err("Pipeline is already running".to_string().into());
        }

        // RAII guard ensures PIPELINE_RUNNING is reset even on early return
        let _guard = PipelineGuard;

        // If the model isn't loaded yet but is downloaded, start eager loading.
        // The file decode step below takes time, so the model may be ready by
        // the time we need it.
        if !transcription::is_transcription_ready() {
            if !transcription::download::check_model_downloaded(None) {
                return Err(
                "No transcription model downloaded. Open Settings \u{2192} Speech to get started."
                    .to_string()
                    .into(),
            );
            }
            tracing::info!(
                "Pipeline: Model not loaded yet, starting eager background load for import"
            );
            std::thread::spawn(|| {
                transcription::warmup_transcription();
            });
        }

        // Reset cancellation signal
        IMPORT_CANCELLED.store(false, Ordering::SeqCst);

        // Build config with auto_copy and auto_paste disabled (manual copy from UI)
        let mut config = config_or_settings(config)?;
        config.auto_copy = false;
        config.auto_paste = false;
        config.from_file = true;

        // Generate output path for the decoded WAV
        let recordings_dir = crate::config::data_dir().join("Recordings");
        std::fs::create_dir_all(&recordings_dir)
            .map_err(|e| format!("Failed to create recordings directory: {}", e))?;

        let filename = format!(
            "{IMPORT_PREFIX}{}.wav",
            chrono::Utc::now().format("%Y%m%d_%H%M%S")
        );
        let output_wav = recordings_dir.join(&filename);

        // Decode the audio file to 16kHz mono WAV (CPU-bound, run off async runtime)
        emit_progress(
            &app,
            PipelineState::Converting,
            "Converting audio format...",
        );

        let input_path = PathBuf::from(&file_path);
        let output_path = output_wav.clone();
        let decode_result = tokio::task::spawn_blocking(move || {
            crate::audio::decode::decode_audio_to_wav(&input_path, &output_path, &IMPORT_CANCELLED)
        })
        .await
        .map_err(|e| format!("Decode task failed: {}", e))?;

        let _duration = decode_result?;

        let wav_path = output_wav.to_string_lossy().to_string();
        tracing::info!("Pipeline: Decoded to {}", wav_path);

        // Run the standard processing pipeline
        let result = process_audio(
            &app,
            &wav_path,
            &config,
            &transcription::live::LiveOutput::default(),
        )
        .await;

        // Emit completion event
        match &result {
            Ok(r) => {
                tracing::info!("Pipeline: Emitting pipeline-complete event");
                if let Err(e) = app.emit("pipeline-complete", r) {
                    tracing::error!("Pipeline: Failed to emit pipeline-complete: {}", e);
                }
            }
            // Only the converted copy: the user's file is untouched.
            Err(e) if is_no_speech_error(e) => delete_silent_wav(&wav_path),
            Err(e) => {
                tracing::error!("Pipeline: File transcription failed: {}", e);
                emit_progress(&app, PipelineState::Failed, e);
            }
        }

        result.map_err(Into::into)
    })
    .await
}

/// Re-transcribe an existing history record using the current model.
///
/// Looks up the audio file from the DB record, re-runs the transcription
/// pipeline, and updates the record in place. Does not copy/paste output.
#[tauri::command]
pub async fn pipeline_retranscribe(
    app: AppHandle,
    transcription_id: String,
    config: Option<PipelineConfig>,
) -> Result<PipelineResult, Error> {
    tauri_plugin_telemetry::traced("pipeline_retranscribe", async move {
        tracing::info!("Pipeline: retranscribe called for id={}", transcription_id);

        // Look up the existing record from the database
        let existing = database::transcription::get_transcription(&transcription_id)
            .map_err(|e| format!("Failed to read transcription: {}", e))?
            .ok_or_else(|| format!("Transcription '{}' not found", transcription_id))?;

        let audio_path = existing
            .audio_path
            .as_deref()
            .ok_or("This transcription has no associated audio file")?;

        // Check the file still exists on disk
        if !std::path::Path::new(audio_path).exists() {
            return Err(
                "Audio file no longer available. It may have been deleted via Storage cleanup."
                    .to_string()
                    .into(),
            );
        }

        if PIPELINE_RUNNING.swap(true, Ordering::SeqCst) {
            return Err("Pipeline is already running".to_string().into());
        }

        // RAII guard ensures PIPELINE_RUNNING is reset even on early return
        let _guard = PipelineGuard;

        // Ensure model is loaded
        if !transcription::is_transcription_ready() {
            if !transcription::download::check_model_downloaded(None) {
                return Err(
                "No transcription model downloaded. Open Settings \u{2192} Speech to get started."
                    .to_string()
                    .into(),
            );
            }
            tracing::info!(
                "Pipeline: Model not loaded, starting eager background load for retranscribe"
            );
            std::thread::spawn(|| {
                transcription::warmup_transcription();
            });
        }

        // Build config with output disabled (retranscribe from history, not at cursor)
        let mut config = config_or_settings(config)?;
        config.auto_copy = false;
        config.auto_paste = false;
        config.from_file = std::path::Path::new(audio_path)
            .file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with(IMPORT_PREFIX));

        // Run the core transcription pipeline
        let output = run_transcription_pipeline(&app, audio_path, &config).await?;

        // Read-modify-write: update only the fields that changed
        let mut updated = existing;
        updated.text = output.text.clone();
        updated.raw_text = stored_raw_text(&output.text, &output.raw_text);
        updated.is_enhanced = output.is_enhanced;
        updated.enhancement_prompt = if output.is_enhanced {
            Some(config.enhancement_prompt.clone())
        } else {
            None
        };
        updated.transcription_model_name = output.transcription_model_name.clone();
        updated.transcription_duration_seconds = Some(output.transcription_duration_seconds);
        updated.enhancement_model_name = output.enhancement_model_name.clone();
        updated.enhancement_duration_seconds = output.enhancement_duration_seconds;

        // Persist to database
        database::transcription::update_transcription(&updated)
            .map_err(|e| format!("Failed to update transcription: {}", e))?;

        tracing::info!("Pipeline: Retranscribed and updated id={}", updated.id);

        emit_progress(&app, PipelineState::Completed, "Done");

        let result = PipelineResult {
            success: true,
            text: output.text,
            raw_text: output.raw_text,
            is_enhanced: output.is_enhanced,
            duration_seconds: updated.duration_seconds,
            audio_path: updated.audio_path,
            error: None,
            transcription_id: Some(updated.id),
            transcription_model_name: output.transcription_model_name,
            transcription_duration_seconds: Some(output.transcription_duration_seconds),
            enhancement_model_name: output.enhancement_model_name,
            enhancement_duration_seconds: output.enhancement_duration_seconds,
        };

        if let Err(e) = app.emit("pipeline-complete", &result) {
            tracing::error!("Pipeline: Failed to emit pipeline-complete: {}", e);
        }

        Ok(result)
    })
    .await
}

/// Toggle recording from the single source of truth: the armed flag.
///
/// Reads `crate::audio::is_recording()` — the authority — and either starts or
/// stops.  The frontend must NOT decide start vs stop independently; it calls
/// this command and updates its display from the returned `ToggleOutcome`.
///
/// The stop cue plays here, immediately before capture disarms, so it always
/// matches the decided action. The record key's start cue is played by
/// [`hotkey_toggle`] just before it calls this.
pub async fn pipeline_toggle_recording(
    app: AppHandle,
    config: Option<PipelineConfig>,
    intent: Option<ToggleIntent>,
) -> Result<ToggleOutcome, Error> {
    tauri_plugin_telemetry::traced("pipeline_toggle_recording", async move {
        // A key-up in hold-to-record mode (#111) is not a toggle: it must stop a
        // running recording and, crucially, must never START one. Inferring from
        // `is_recording()` gets that wrong whenever the press failed or has not
        // landed yet, and the user is then holding a key that started nothing and
        // released one that started everything.
        if intent.unwrap_or_default() == ToggleIntent::StopOnly && !crate::audio::is_recording() {
            return Ok(ToggleOutcome::Ignored);
        }

        if crate::audio::is_recording() {
            // --- STOP ---
            // Play BONG now, before disarming, so the sound is always paired with
            // the action decided from the authority.
            crate::sound::play_sound(crate::sound::SoundEvent::RecordingStop);

            pipeline_stop_and_process(app, config).await?;
            Ok(ToggleOutcome::Stopped)
        } else {
            // --- START ---
            let path = pipeline_start_recording(app)?;
            Ok(ToggleOutcome::Started { path })
        }
    })
    .await
}

/// The record key's one path, for every hotkey source (global shortcut, bare
/// modifier, tray). Past the dispatcher's 50 ms key-bounce filter, presses queue
/// and are acted on in order, in Rust: none is dropped, and none waits on the settings
/// window, whose webview macOS throttles while it is hidden. A second tap that
/// lands while the first is still opening the microphone stops the recording
/// the moment it has started.
pub(crate) fn hotkey_toggle(intent: ToggleIntent) {
    static QUEUE: std::sync::OnceLock<tokio::sync::mpsc::UnboundedSender<ToggleIntent>> =
        std::sync::OnceLock::new();
    let queue = QUEUE.get_or_init(|| {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<ToggleIntent>();
        tauri::async_runtime::spawn(async move {
            while let Some(intent) = rx.recv().await {
                let Some(app) = crate::app_handle::get() else {
                    continue;
                };
                // The start cue is decided here, against the state this press
                // actually meets, so a quick second tap never chimes "start"
                // for what is a stop.
                if intent == ToggleIntent::Toggle {
                    crate::recording_indicator::maybe_play_start_indicator(&app);
                }
                let result = match effective_pipeline_config() {
                    Ok(config) => {
                        pipeline_toggle_recording(app.clone(), Some(config), Some(intent)).await
                    }
                    Err(e) => Err(e),
                };
                if let Err(e) = result {
                    tracing::error!(error = %e, "Record key failed");
                    let _ = crate::recording_indicator::hide_recording_indicator(app.clone());
                    emit_progress(&app, PipelineState::Failed, &e.to_string());
                }
            }
        });
        tx
    });
    let _ = queue.send(intent);
}

/// What the caller wants, when it knows something `is_recording()` does not.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ToggleIntent {
    /// Decide from the current state. The hotkey's toggle behaviour, and the
    /// default when a caller passes nothing.
    #[default]
    Toggle,
    /// Stop a running recording; do nothing if there is none. Hold-to-record's
    /// key-up (#111), which must never start one.
    StopOnly,
}

/// The outcome of a `pipeline_toggle_recording` call.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum ToggleOutcome {
    /// A new recording was started; contains the WAV path.
    Started { path: String },
    /// An active recording was stopped; processing is detached.
    Stopped,
    /// Nothing to do — a `StopOnly` call with no recording running. Not an
    /// error: a key-up after a press that never started is ordinary.
    Ignored,
}

/// Emit a pipeline progress event
fn emit_progress(app: &AppHandle, state: PipelineState, message: &str) {
    emit_progress_with_device(app, state, message, None);
}

/// Emit a pipeline progress event with optional device name
fn emit_progress_with_device(
    app: &AppHandle,
    state: PipelineState,
    message: &str,
    device_name: Option<String>,
) {
    let progress = PipelineProgress {
        state,
        message: message.to_string(),
        device_name,
    };
    if let Err(e) = app.emit("pipeline-progress", &progress) {
        tracing::warn!("Failed to emit pipeline progress: {}", e);
    }
}

/// Emit the authoritative system state on the `recording-state` channel.
///
/// The payload is always derived from `get_pipeline_state()` so that a
/// completion event from a detached task cannot report `Idle` or `Completed`
/// while a new recording is already active (because `get_pipeline_state()`
/// prioritises `Recording` via `is_recording()`).
fn emit_recording_state(app: &AppHandle) {
    let current = get_pipeline_state();
    if let Err(e) = app.emit("recording-state", current) {
        tracing::warn!("Failed to emit recording-state: {}", e);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recording_indicator::testing;

    /// Config with every text stage off, as a baseline to switch on one at a time.
    fn bare_config() -> PipelineConfig {
        PipelineConfig {
            apply_dictionary: false,
            apply_filtering: false,
            normalise_whitespace: false,
            cleanup_punctuation: false,
            sentence_case: false,
            voice_formatting_commands: false,
            from_file: false,
            language: english(),
            dictation_cleanup: false,
            enhancement_enabled: false,
            enhancement_model: String::new(),
            enhancement_prompt: String::new(),
            enhancement_prompt_id: None,
            auto_copy: false,
            auto_paste: false,
            insertion_method: "paste".to_string(),
            auto_submit: crate::config::AutoSubmit::Off,
        }
    }

    #[test]
    fn post_processing_is_a_no_op_when_every_stage_is_disabled() {
        let config = bare_config();
        let input = "um so the  Thing is".to_string();

        let out = apply_text_post_processing(input.clone(), &config)
            .expect("post-processing must not fail");

        assert_eq!(out, input, "no stage was enabled, so nothing may change");
    }

    #[test]
    fn post_processing_repairs_ampersands_with_every_stage_disabled() {
        let out = apply_text_post_processing("P<unk>L and S and P".to_string(), &bare_config())
            .expect("post-processing must not fail");

        assert_eq!(out, "P&L and S&P");
    }

    #[test]
    fn post_processing_applies_filters_when_filtering_is_enabled() {
        let config = PipelineConfig {
            apply_filtering: true,
            dictation_cleanup: true,
            ..bare_config()
        };

        let out = apply_text_post_processing("um so it works".to_string(), &config)
            .expect("post-processing must not fail");

        assert!(
            !out.contains("um "),
            "filler removal is a filter stage and must run: {out:?}"
        );
    }

    #[test]
    fn post_processing_applies_australian_spelling_when_enabled() {
        let config = PipelineConfig {
            apply_filtering: true,
            dictation_cleanup: true,
            ..bare_config()
        };

        let out = apply_text_post_processing("the color of the organization".to_string(), &config)
            .expect("post-processing must not fail");

        assert!(
            out.contains("colour") && out.contains("organisation"),
            "Australian spelling is a filter stage and must run: {out:?}"
        );
    }

    #[test]
    fn post_processing_skips_dictation_cleanup_when_off() {
        let config = PipelineConfig {
            apply_filtering: true,
            dictation_cleanup: false,
            ..bare_config()
        };
        let input = "um the color is twenty three";

        let out = apply_text_post_processing(input.to_string(), &config)
            .expect("post-processing must not fail");

        assert_eq!(out, input, "the cleanup stage is off, so it must not run");
    }

    #[test]
    fn post_processing_never_applies_ai_enhancement() {
        // Enhancement is the deliberate fork between the two paths: the live
        // path may run it, file transcription never does. If enhancement ever
        // moves into the shared function, this fails.
        let config = PipelineConfig {
            enhancement_enabled: true,
            ..bare_config()
        };
        let input = "this text is not rewritten".to_string();

        let out = apply_text_post_processing(input.clone(), &config)
            .expect("post-processing must not fail");

        assert_eq!(
            out, input,
            "enhancement_enabled must have no effect on the shared text stages"
        );
    }

    #[test]
    fn test_pipeline_state_serialisation() {
        let state = PipelineState::Recording;
        let json = serde_json::to_string(&state).unwrap();
        assert_eq!(json, "\"recording\"");

        let deserialised: PipelineState = serde_json::from_str(&json).unwrap();
        assert_eq!(deserialised, PipelineState::Recording);

        // Verify new Converting state serialises correctly
        let converting = PipelineState::Converting;
        let json = serde_json::to_string(&converting).unwrap();
        assert_eq!(json, "\"converting\"");
    }

    #[test]
    fn test_pipeline_result_serialisation() {
        let result = PipelineResult {
            success: true,
            text: "Hello world".to_string(),
            raw_text: "hello world".to_string(),
            is_enhanced: false,
            duration_seconds: Some(5.5),
            audio_path: Some("/tmp/test.wav".to_string()),
            error: None,
            transcription_id: Some("abc123".to_string()),
            transcription_model_name: Some("ggml-large-v3-turbo".to_string()),
            transcription_duration_seconds: Some(1.2),
            enhancement_model_name: None,
            enhancement_duration_seconds: None,
        };

        let json = serde_json::to_string(&result).unwrap();
        assert!(json.contains("\"success\":true"));
        assert!(json.contains("\"text\":\"Hello world\""));
        assert!(json.contains("\"transcriptionModelName\""));
    }

    /// The ASR's own words are kept whenever anything downstream rewrote them,
    /// enhancement or not — that record is the only way to tell a mis-hearing
    /// from a correction that fired wrongly.
    #[test]
    fn the_asr_original_is_kept_whenever_post_processing_changed_it() {
        // A dictionary or canonical replacement, with no enhancement in sight.
        assert_eq!(
            stored_raw_text("lower the portcullis", "lower the port cullis"),
            Some("lower the port cullis".to_string())
        );
        // Nothing rewrote it, so there is no second version to keep.
        assert_eq!(stored_raw_text("already clean", "already clean"), None);
    }

    #[test]
    fn english_tidying_is_left_off_for_another_language() {
        let config = PipelineConfig {
            apply_filtering: true,
            dictation_cleanup: true,
            voice_formatting_commands: true,
            language: "pt".to_string(),
            ..bare_config()
        };
        // "um" is a Portuguese word, and German spelling is not American.
        for said in [
            "Tenho um gato. Scratch that. Um cão.",
            "Die Organization um zehn.",
        ] {
            assert_eq!(
                apply_text_post_processing(said.to_string(), &config).unwrap(),
                said
            );
        }
        assert!(prompt_for("Fix: {text}", "de").contains("do not translate"));
        assert_eq!(prompt_for("Fix: {text}", "en"), "Fix: {text}");
    }

    #[test]
    fn blank_text_is_never_inserted() {
        assert_eq!(text_to_insert(""), None);
        assert_eq!(text_to_insert(" \n "), None);
        assert_eq!(text_to_insert("Hello world"), Some("Hello world. ".into()));
        assert_eq!(text_to_insert("Hello world,"), Some("Hello world, ".into()));
    }

    /// Hands-free must never end a recording before the user has spoken.
    /// Silence at the top of a recording is someone gathering their thoughts,
    /// not a finished sentence, and stopping there loses the whole utterance.
    #[test]
    fn hands_free_never_stops_before_speech() {
        let timeout = std::time::Duration::from_secs(2);
        assert!(
            !hands_free_should_stop(None, timeout),
            "no speech yet must never trigger auto-stop, however long the silence"
        );
    }

    /// The trigger is the timeout, exactly.
    #[test]
    fn hands_free_stops_at_the_timeout() {
        let timeout = std::time::Duration::from_secs(2);
        assert!(!hands_free_should_stop(Some(0), timeout));
        assert!(
            !hands_free_should_stop(Some(1999), timeout),
            "a pause one tick short of the timeout must not cut the user off"
        );
        assert!(hands_free_should_stop(Some(2000), timeout));
        assert!(hands_free_should_stop(Some(9999), timeout));
    }

    /// A hand-edited config must not be able to set a timeout that stops the
    /// user mid-sentence, or one that never stops at all.
    #[test]
    fn hands_free_timeout_is_clamped() {
        use crate::config::{HANDS_FREE_SILENCE_RANGE, ShortcutConfig};

        let low = ShortcutConfig {
            hands_free_silence_secs: 0.0,
            ..ShortcutConfig::default()
        };
        assert_eq!(
            low.hands_free_silence().as_secs_f32(),
            *HANDS_FREE_SILENCE_RANGE.start()
        );

        let high = ShortcutConfig {
            hands_free_silence_secs: 3600.0,
            ..ShortcutConfig::default()
        };
        assert_eq!(
            high.hands_free_silence().as_secs_f32(),
            *HANDS_FREE_SILENCE_RANGE.end()
        );

        let sane = ShortcutConfig {
            hands_free_silence_secs: 2.5,
            ..ShortcutConfig::default()
        };
        assert_eq!(sane.hands_free_silence().as_secs_f32(), 2.5);
    }

    /// Toggle stays the default: hands-free is opt-in, and an existing config
    /// that predates the setting must not silently gain it.
    #[test]
    fn toggle_remains_the_default_recording_mode() {
        use crate::config::{RecordingMode, ShortcutConfig};
        assert_eq!(
            ShortcutConfig::default().recording_mode,
            RecordingMode::Toggle
        );

        let old: ShortcutConfig = serde_json::from_str("{}").unwrap();
        assert_eq!(old.recording_mode, RecordingMode::Toggle);
        assert_eq!(old.hands_free_silence_secs, 2.0);
    }

    /// A hold-to-record key-up must never START a recording. If the press
    /// failed, or has not landed yet, an inferred toggle would do exactly
    /// that — and the user would be holding a key that started nothing and
    /// have released one that started everything.
    #[test]
    fn stop_only_is_a_no_op_when_nothing_is_recording() {
        assert_eq!(
            toggle_action_from_capturing(false),
            ToggleAction::Start,
            "an inferred toggle would start here, which is the whole problem"
        );
        // The command short-circuits before that inference when the intent is
        // StopOnly and nothing is running; this asserts the intent it keys on.
        assert_eq!(ToggleIntent::default(), ToggleIntent::Toggle);
        assert_ne!(ToggleIntent::StopOnly, ToggleIntent::default());
    }

    /// The intent crosses IPC as snake_case, and an absent one must read as
    /// the ordinary toggle so every existing caller is unchanged.
    #[test]
    fn toggle_intent_round_trips_and_defaults_to_toggle() {
        assert_eq!(
            serde_json::to_string(&ToggleIntent::StopOnly).unwrap(),
            "\"stop_only\""
        );
        assert_eq!(
            serde_json::from_str::<ToggleIntent>("\"toggle\"").unwrap(),
            ToggleIntent::Toggle
        );
        // How the command reads it: an absent intent is the ordinary toggle,
        // so every caller that predates this parameter is unchanged.
        let absent: Option<ToggleIntent> = serde_json::from_str("null").unwrap();
        assert_eq!(absent.unwrap_or_default(), ToggleIntent::Toggle);
    }

    /// The frontend branches on this tag; a rename would silently make the
    /// ignored case look like a failure.
    #[test]
    fn the_ignored_outcome_serialises_as_the_frontend_expects() {
        assert_eq!(
            serde_json::to_string(&ToggleOutcome::Ignored).unwrap(),
            "{\"action\":\"ignored\"}"
        );
    }

    /// What a toggle-recording press will do.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum ToggleAction {
        Start,
        Stop,
    }

    /// Decide the toggle action from the single source of truth: the armed flag.
    ///
    /// Pure function so it can be unit-tested without touching global `is_recording()` state.
    #[inline]
    fn toggle_action_from_capturing(is_capturing: bool) -> ToggleAction {
        if is_capturing {
            ToggleAction::Stop
        } else {
            ToggleAction::Start
        }
    }

    #[test]
    fn test_toggle_action_from_capturing() {
        // The one invariant: is_capturing is the single authority.
        // IDLE (not capturing) → start; pressing while background processing
        // is in-flight must also → start (processing does NOT gate the action).
        assert_eq!(
            toggle_action_from_capturing(false),
            ToggleAction::Start,
            "not capturing → start"
        );
        assert_eq!(
            toggle_action_from_capturing(true),
            ToggleAction::Stop,
            "capturing → stop"
        );
    }

    #[test]
    fn test_processing_guard_increments_and_decrements() {
        // Baseline: whatever value is in the static before this test.
        let before = PROCESSING_COUNT.load(Ordering::SeqCst);

        {
            let _g1 = ProcessingGuard::new();
            assert_eq!(PROCESSING_COUNT.load(Ordering::SeqCst), before + 1);
            {
                let _g2 = ProcessingGuard::new();
                assert_eq!(PROCESSING_COUNT.load(Ordering::SeqCst), before + 2);
            }
            // _g2 dropped
            assert_eq!(PROCESSING_COUNT.load(Ordering::SeqCst), before + 1);
        }
        // _g1 dropped
        assert_eq!(PROCESSING_COUNT.load(Ordering::SeqCst), before);
    }

    // ── No-speech / silent-recording tests ─────────────────────────────────

    /// `is_no_speech_error` must return true only for the exact sentinel string.
    /// Any other message — including a prefix-match — must return false so we
    /// never suppress a genuine failure.
    #[test]
    fn test_is_no_speech_error_exact_match_only() {
        assert!(
            is_no_speech_error(NO_SPEECH_ERROR),
            "sentinel should match itself"
        );
        assert!(
            !is_no_speech_error(""),
            "empty string must not match sentinel"
        );
        assert!(
            !is_no_speech_error("Transcription failed"),
            "unrelated error must not match"
        );
        assert!(
            !is_no_speech_error("Transcription produced no text: extra detail"),
            "a message that merely starts with the sentinel must not match"
        );
    }

    /// The titles of the notices sent, checking each came with the error cue.
    fn titles(notices: &std::sync::Mutex<Vec<serde_json::Value>>) -> Vec<String> {
        let notices = notices.lock().unwrap();
        assert_eq!(
            crate::sound::REQUESTED.take(),
            vec![crate::sound::SoundEvent::Error; notices.len()]
        );
        notices
            .iter()
            .map(|n| n["title"].as_str().unwrap().to_string())
            .collect()
    }

    fn silent_wav(dir: &std::path::Path, secs: u32) -> String {
        let path = dir.join("silent.wav");
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 16_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::create(&path, spec).unwrap();
        for _ in 0..secs * 16_000 {
            writer.write_sample(0i16).unwrap();
        }
        writer.finalize().unwrap();
        path.to_string_lossy().into_owned()
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn an_empty_result_with_speech_keeps_the_recording_in_history() {
        let data = testing::data_dir();
        database::initialise_database().unwrap();
        let (app, notices) = testing::mock_app();
        let wav = data.path().join("speech.wav");
        std::fs::copy(
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/fixtures/speech_no_custom_terms.wav"
            ),
            &wav,
        )
        .unwrap();
        let wav = wav.to_string_lossy().into_owned();

        settle_empty_recording(app.handle(), &wav).await;

        assert!(std::path::Path::new(&wav).exists(), "speech was deleted");
        let rows = database::transcription::list_transcriptions(None, None).unwrap();
        let row = rows
            .iter()
            .find(|r| r.audio_path.as_deref() == Some(wav.as_str()))
            .expect("a History row");
        assert_eq!(row.text, "");
        assert!(row.duration_seconds.unwrap() > 3.0);
        assert_eq!(titles(&notices), ["No words came back"]);
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn a_long_silent_recording_is_deleted_and_reported() {
        let data = testing::data_dir();
        let (app, notices) = testing::mock_app();
        let wav = silent_wav(data.path(), 4);

        settle_empty_recording(app.handle(), &wav).await;

        assert!(!std::path::Path::new(&wav).exists());
        assert_eq!(titles(&notices), ["No speech heard"]);
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn a_short_silent_recording_is_deleted_quietly() {
        let data = testing::data_dir();
        let (app, notices) = testing::mock_app();
        let wav = silent_wav(data.path(), 1);

        settle_empty_recording(app.handle(), &wav).await;

        assert!(!std::path::Path::new(&wav).exists());
        assert!(titles(&notices).is_empty());
    }

    #[test]
    #[serial_test::serial]
    fn a_failed_paste_is_reported_and_success_is_not() {
        let _data = testing::data_dir();
        let (app, notices) = testing::mock_app();

        report_output(app.handle(), None, None);
        assert!(titles(&notices).is_empty());

        let failure = InsertFailure::Paste("no access".to_string());
        report_output(app.handle(), Some(&failure), None);

        assert_eq!(titles(&notices), ["Could not paste"]);
        assert_eq!(notices.lock().unwrap()[0]["cause"], "no access");
    }

    #[test]
    #[serial_test::serial]
    fn a_failed_history_save_is_reported() {
        let _data = testing::data_dir();
        let (app, notices) = testing::mock_app();
        let error = DatabaseError::NotInitialised.to_string();

        report_output(app.handle(), None, Some(&error));

        assert_eq!(titles(&notices), ["Not saved to History"]);
        assert_eq!(notices.lock().unwrap()[0]["cause"], error.as_str());
    }

    /// With History lost too, a notice must not send the user there.
    #[test]
    fn a_double_failure_is_one_notice_that_admits_both() {
        let paste = InsertFailure::Paste("a".to_string());
        let notice = output_notice(Some(&paste), Some("b")).unwrap();
        assert_eq!(notice.title, "Could not paste");
        assert_eq!(
            notice.detail,
            format!("Not in History either. Press {PASTE_KEY} to paste.")
        );
        assert_eq!(notice.cause.as_deref(), Some("a; b"));

        let typing = InsertFailure::Typing("a".to_string());
        assert_eq!(
            output_notice(Some(&typing), Some("b")).unwrap().detail,
            "They could not be saved to History either."
        );
        assert_eq!(
            output_notice(Some(&InsertFailure::Unconfirmed), None)
                .unwrap()
                .title,
            "Paste not confirmed"
        );
    }

    // ── catch_post_processing tests ────────────────────────────────────────────

    /// A panicking closure must be caught and returned as Err containing the
    /// panic message, so one bad transcription does not abort the whole app.
    #[test]
    fn test_catch_post_processing_captures_panic() {
        let result = catch_post_processing(|| panic!("boom"));
        assert!(result.is_err(), "panicking closure must return Err");
        let msg = result.unwrap_err();
        assert!(
            msg.contains("boom"),
            "error message must contain the panic payload; got: {msg}"
        );
    }

    /// A non-panicking closure must return its value as Ok.
    #[test]
    fn test_catch_post_processing_ok_on_success() {
        let result = catch_post_processing(|| "hello".to_string());
        assert_eq!(result, Ok("hello".to_string()));
    }

    /// A panic with a formatted (String) payload is also captured. This covers
    /// the `String` downcast branch, distinct from the `&str` literal branch
    /// exercised by `test_catch_post_processing_captures_panic`.
    #[test]
    fn test_catch_post_processing_captures_string_panic() {
        let detail = String::from("formatted-detail");
        let result = catch_post_processing(move || panic!("{detail}"));
        assert!(result.is_err(), "panicking closure must return Err");
        assert!(
            result.unwrap_err().contains("formatted-detail"),
            "error message must contain the formatted String panic payload"
        );
    }
}
