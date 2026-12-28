//! Configuration management for Thoth
//!
//! Provides persistent settings storage with schema versioning and migrations.
//! Configuration is stored in `~/.thoth/config.json` and is accessible from
//! both the Rust backend and the Svelte frontend via IPC commands.

use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use std::sync::OnceLock;

use crate::TELEMETRY_TARGET;
use crate::enhancement;
use crate::error::Error;

pub mod ipc;

/// Current config schema version
const CURRENT_VERSION: u32 = 1;

/// Global config instance for caching
static CONFIG: OnceLock<RwLock<Config>> = OnceLock::new();

/// Integrations configuration (Local Control API, MCP server)
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct IntegrationsConfig {
    /// Whether the Local Control API HTTP server is enabled
    #[serde(alias = "apiEnabled")]
    pub api_enabled: bool,
    /// Port for the Local Control API (default 8765)
    #[serde(alias = "apiPort")]
    pub api_port: u16,
    /// Whether the MCP server is enabled
    #[serde(alias = "mcpEnabled")]
    pub mcp_enabled: bool,
    /// Whether `thoth start|stop|toggle|cancel` may drive the running app
    #[serde(alias = "cliControl")]
    pub cli_control: bool,
}

fn default_api_port() -> u16 {
    8765
}

impl Default for IntegrationsConfig {
    fn default() -> Self {
        Self {
            // Control API and MCP server default ON. They bind 127.0.0.1 only and
            // require the bearer token, so they are not network-exposed; defaulting
            // on means MCP-capable assistants work out of the box. The token is
            // held in a dedicated reset-proof store (control_api::token_store).
            api_enabled: true,
            api_port: default_api_port(),
            mcp_enabled: true,
            cli_control: false,
        }
    }
}

/// Word-list publishing configuration (WebDAV). Off by default: a user who
/// never sets up word-list sync keeps the purely local built-in lists.
///
/// The password never lives in config.json — `publish` holds it in a
/// dedicated owner-only file, the same pattern as the control-API token.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PublishConfig {
    /// Whether edits are published to the WebDAV file
    pub enabled: bool,
    /// The WebDAV URL of the shared word-list file
    pub url: String,
    /// The WebDAV username (basic auth); empty for anonymous access
    pub username: String,
}

/// External dictionary (a word-list service): the service's lists replace the local ones.
/// Off by default. The app password lives in its own owner-only file.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ExternalDictionaryConfig {
    pub enabled: bool,
    /// The service's base URL, e.g. `https://words.example.com`
    pub url: String,
    /// The device's login (basic auth)
    pub username: String,
    /// Machine name sent as `X-Wordhoard-Device`; empty uses the hostname
    pub device: String,
    /// A credential helper: a command whose stdout is the app password, the way
    /// `telemetry.headers_helper` vends the OTLP credential. Set, it is the only
    /// source; empty, the manually entered password is used.
    pub credential_helper: String,
}

/// Meeting mode. Off by default: nothing of it runs until enabled.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct MeetingsConfig {
    pub enabled: bool,
}

/// Main configuration structure
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Schema version for migrations
    pub version: u32,
    /// Audio recording settings
    pub audio: AudioConfig,
    /// Transcription settings
    pub transcription: TranscriptionConfig,
    /// Keyboard shortcut settings
    pub shortcuts: ShortcutConfig,
    /// AI enhancement settings
    pub enhancement: EnhancementConfig,
    /// General application settings
    pub general: GeneralConfig,
    /// Recorder window settings
    pub recorder: RecorderConfig,
    /// Integrations settings (Local Control API, MCP)
    pub integrations: IntegrationsConfig,
    /// Telemetry exporter settings
    pub telemetry: TelemetryConfig,
    /// Word-list publishing settings (WebDAV)
    pub publish: PublishConfig,
    /// External dictionary service settings
    pub external_dictionary: ExternalDictionaryConfig,
    /// Meeting mode settings
    pub meetings: MeetingsConfig,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            version: CURRENT_VERSION,
            audio: AudioConfig::default(),
            transcription: TranscriptionConfig::default(),
            shortcuts: ShortcutConfig::default(),
            enhancement: EnhancementConfig::default(),
            general: GeneralConfig::default(),
            recorder: RecorderConfig::default(),
            integrations: IntegrationsConfig::default(),
            telemetry: TelemetryConfig::default(),
            publish: PublishConfig::default(),
            external_dictionary: ExternalDictionaryConfig::default(),
            meetings: MeetingsConfig::default(),
        }
    }
}

/// Audio recording configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioConfig {
    /// Selected audio input device ID (None for system default)
    pub device_id: Option<String>,
    /// Sample rate in Hz (default: 16000 for transcription)
    pub sample_rate: u32,
    /// Whether to play audio feedback sounds
    pub play_sounds: bool,
    /// Volume for the recording cues, 0.0 (silent) to 1.0 (full).
    ///
    /// Defaulted rather than required so configs written before the setting
    /// existed keep working and simply play at full volume.
    #[serde(default = "default_sound_volume")]
    pub sound_volume: f32,
    /// Keep the cpal input stream open between recordings ("warm stream").
    ///
    /// When true (default), the device is opened once and kept playing with an
    /// armed flag gating writes to the recording buffer. Start latency drops
    /// from ~150ms to near-zero. The stream is torn down after 45s of inactivity.
    /// When false, the device is opened and closed on every recording (original
    /// behaviour); the mic indicator only shows levels during active recording.
    #[serde(default = "default_true")]
    pub warm_stream: bool,
    /// Fade the computer's sound out while dictating
    pub fade_while_recording: bool,
}

impl Default for AudioConfig {
    fn default() -> Self {
        Self {
            device_id: None,
            sample_rate: 16000,
            play_sounds: true,
            sound_volume: default_sound_volume(),
            warm_stream: true,
            fade_while_recording: false,
        }
    }
}

/// Key combination sent after a successful insertion to submit the text.
///
/// Chat interfaces disagree on the send binding (Enter in Slack and iMessage,
/// Ctrl/Cmd+Enter in Discord threads, Gmail and many web forms), so this is a
/// choice rather than a boolean.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AutoSubmit {
    /// Send nothing after inserting. The default: dictation must not press keys
    /// the user did not ask for.
    #[default]
    Off,
    /// Plain Return.
    Enter,
    /// Control+Return.
    CtrlEnter,
    /// Command+Return on macOS; Control+Return elsewhere, since there is no
    /// Command key to press.
    CmdEnter,
}

/// Which external tool synthesises keystrokes on Linux.
///
/// Linux has no single working answer: `wtype` needs the
/// `zwp_virtual_keyboard_manager_v1` protocol, which KWin and Mutter do not
/// implement; `xdotool` is X11-only; `ydotool` and `dotool` go through
/// `/dev/uinput` and work anywhere but need permission set up. So the chain is
/// chosen per session, and pinned by the user when a session picks badly.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TypingTool {
    /// Order the tools by what the session is (Wayland/X11, KDE/GNOME/other).
    #[default]
    Auto,
    /// Native Wayland, virtual-keyboard protocol. Not KDE or GNOME.
    Wtype,
    /// KDE's own Fake Input protocol.
    Kwtype,
    /// `/dev/uinput`, reads commands on stdin.
    Dotool,
    /// `/dev/uinput`, via its own daemon.
    Ydotool,
    /// X11 only.
    Xdotool,
    /// The in-process fallback. On Wayland it drives XWayland, which is what
    /// raises GNOME's "Allow Remote Interaction" prompt.
    Enigo,
}

/// Transcription engine configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct TranscriptionConfig {
    /// The model that transcribes the saved recording (e.g., "ggml-large-v3-turbo",
    /// "parakeet-tdt-0.6b-v2-int8"). If None, uses the recommended model from
    /// the manifest. Never a streaming model: see [`normalise_live_selection`].
    pub model_id: Option<String>,
    /// Show words in the recording indicator while speaking, decoded by the
    /// manifest's streaming model. Display only: the final text always comes
    /// from `model_id` over the saved recording.
    #[serde(default)]
    pub live_words: bool,
    /// Whether to automatically copy transcription to clipboard
    pub auto_copy: bool,
    /// Whether to automatically paste transcription at cursor
    pub auto_paste: bool,
    /// Key combination to send after a successful insertion, to submit the text.
    ///
    /// Off by default. Different chat interfaces bind different send shortcuts,
    /// hence the choice rather than a plain boolean.
    #[serde(default)]
    pub auto_submit: AutoSubmit,
    /// Whether to collapse runs of whitespace and trim leading/trailing spaces
    #[serde(default = "default_true")]
    pub normalise_whitespace: bool,
    /// Whether to fix spacing around punctuation marks
    #[serde(default = "default_true")]
    pub cleanup_punctuation: bool,
    /// Whether to capitalise the first word of each sentence
    #[serde(default)]
    pub sentence_case: bool,
    /// Whether to convert spoken formatting commands ("new paragraph" / "new
    /// line") into line breaks. Defaults on — the dictation convention used by
    /// macOS Dictation, Dragon and Talon.
    #[serde(default = "default_true")]
    pub voice_formatting_commands: bool,
    /// Whether the dictation cleanup stage runs (numbers, times, money, units,
    /// fillers, Australian spelling).
    #[serde(default = "default_true")]
    pub dictation_cleanup: bool,
    /// Feed the user's dictionary and canonical terms to the decoder as an
    /// initial prompt, so an uncommon name is recognised rather than corrected
    /// afterwards. Whisper-only; the escape hatch for a prompt that starts
    /// pulling its own words into unrelated audio.
    #[serde(default = "default_true")]
    pub vocabulary_bias: bool,
    /// Which Linux tool types the text. Ignored on macOS.
    ///
    /// `Auto` orders the candidates by what the session is. Pinning one moves
    /// it to the front of that order; it does NOT remove the rest, so a pinned
    /// tool that is missing or fails still leaves the user able to dictate.
    #[serde(default)]
    pub typing_tool: TypingTool,
    /// Unload the transcription model after this many seconds with no use.
    ///
    /// `None` means never, which is the default: unloading trades the next
    /// dictation's latency (a full model load, seconds) for memory the user may
    /// not need back, so it is opt-in rather than a surprise.
    #[serde(default)]
    pub model_idle_unload_secs: Option<u64>,
}

fn default_true() -> bool {
    true
}

/// Recording cues play at full volume unless the user turns them down.
fn default_sound_volume() -> f32 {
    1.0
}

impl Default for TranscriptionConfig {
    fn default() -> Self {
        Self {
            model_id: None,
            live_words: false,
            auto_copy: false,
            auto_paste: true,
            auto_submit: AutoSubmit::Off,
            normalise_whitespace: true,
            cleanup_punctuation: true,
            sentence_case: false,
            voice_formatting_commands: true,
            dictation_cleanup: true,
            vocabulary_bias: true,
            typing_tool: TypingTool::default(),
            model_idle_unload_secs: None,
        }
    }
}

/// How a recording ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RecordingMode {
    /// Toggle mode: press to start, press again to stop
    #[default]
    Toggle,
    /// Hands-free: press once to start, and silence ends it (#88).
    HandsFree,
    /// Hold to record: recording runs for exactly as long as the key is held
    /// (#111). The classic push-to-talk.
    HoldToRecord,
    /// Tap or hold (#185): a press starts recording; a tap latches it until the
    /// next press, and a hold past the threshold stops it on release. Where a
    /// transport sends no release (Hyprland's FIFO) it behaves as Toggle.
    TapOrHold,
}

/// Bounds on `hands_free_silence_secs`.
///
/// The floor sits above a natural pause for breath — that is what stops
/// hands-free cutting someone off mid-thought — and the ceiling keeps a user
/// who walked away from recording indefinitely.
pub const HANDS_FREE_SILENCE_RANGE: std::ops::RangeInclusive<f32> = 0.8..=10.0;

fn default_hands_free_silence_secs() -> f32 {
    2.0
}

/// Keyboard shortcut configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ShortcutConfig {
    /// Toggle recording shortcut (e.g., "F13")
    pub toggle_recording: String,
    /// Alternative toggle recording shortcut
    pub toggle_recording_alt: Option<String>,
    /// Copy last transcription shortcut
    pub copy_last: Option<String>,
    /// Toggle AI enhancement on/off shortcut (unbound by default)
    pub toggle_enhancement: Option<String>,
    /// Show the History window
    pub open_history: Option<String>,
    /// Throw the current recording away (unbound by default)
    pub cancel_recording: Option<String>,
    /// How a recording ends: on a second press, or by itself on silence.
    pub recording_mode: RecordingMode,
    /// Seconds of silence that end a hands-free recording.
    ///
    /// Ignored in `Toggle` mode. Read through
    /// [`ShortcutConfig::hands_free_silence`], which clamps it, so a
    /// hand-edited config cannot stop the user mid-sentence or never stop.
    #[serde(default = "default_hands_free_silence_secs")]
    pub hands_free_silence_secs: f32,
}

impl ShortcutConfig {
    /// The hands-free silence timeout, clamped to [`HANDS_FREE_SILENCE_RANGE`].
    pub fn hands_free_silence(&self) -> std::time::Duration {
        let secs = self.hands_free_silence_secs.clamp(
            *HANDS_FREE_SILENCE_RANGE.start(),
            *HANDS_FREE_SILENCE_RANGE.end(),
        );
        std::time::Duration::from_secs_f32(secs)
    }
}

/// The primary record key a fresh install gets.
///
/// Right Shift on macOS: every keyboard has it, a bare tap of it clashes with
/// nothing, and it is what the operator decided on 10/09/2026 (F13 exists on
/// almost no keyboard). A modifier-only binding cannot be read on Wayland
/// (docs/development/linux-setup.md), so every other platform keeps F13.
fn default_toggle_recording() -> &'static str {
    if cfg!(target_os = "macos") {
        "ShiftRight"
    } else {
        "F13"
    }
}

impl Default for ShortcutConfig {
    fn default() -> Self {
        Self {
            toggle_recording: default_toggle_recording().to_string(),
            // The frontend does not restate this default: it reads it from
            // get_default_config, and shortcut_defaults_match_typescript asserts
            // no copy has crept back in.
            toggle_recording_alt: Some("CommandOrControl+Shift+Space".to_string()),
            copy_last: Some("F14".to_string()),
            toggle_enhancement: None,
            open_history: Some("CommandOrControl+Shift+H".to_string()),
            cancel_recording: None,
            recording_mode: RecordingMode::default(),
            hands_free_silence_secs: default_hands_free_silence_secs(),
        }
    }
}

/// AI enhancement configuration
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct EnhancementConfig {
    /// Whether AI enhancement is enabled
    pub enabled: bool,
    /// Model name (used by whichever backend is active)
    pub model: String,
    /// Selected prompt template ID
    pub prompt_id: String,
    /// Ollama server URL (unchanged from pre-existing config)
    pub ollama_url: String,
    /// Active backend: "ollama" (default) or "openai_compat"
    #[serde(default = "default_backend")]
    pub backend: String,
    /// OpenAI-compatible server base URL
    #[serde(default = "default_openai_compat_url")]
    pub openai_compat_url: String,
    /// Optional API key for the OpenAI-compatible endpoint
    #[serde(default)]
    pub api_key: Option<String>,
}

impl std::fmt::Debug for EnhancementConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EnhancementConfig")
            .field("enabled", &self.enabled)
            .field("model", &self.model)
            .field("prompt_id", &self.prompt_id)
            .field("ollama_url", &self.ollama_url)
            .field("backend", &self.backend)
            .field("openai_compat_url", &self.openai_compat_url)
            .field("api_key", &self.api_key.as_ref().map(|_| "***redacted***"))
            .finish()
    }
}

fn default_backend() -> String {
    "ollama".to_string()
}

fn default_openai_compat_url() -> String {
    "http://localhost:1234".to_string()
}

impl Default for EnhancementConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            model: "llama3.2".to_string(),
            prompt_id: "fix-grammar".to_string(),
            ollama_url: "http://localhost:11434".to_string(),
            backend: default_backend(),
            openai_compat_url: default_openai_compat_url(),
            api_key: None,
        }
    }
}

/// Recording indicator visual style
#[derive(Debug, Default, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum IndicatorStyle {
    /// Small dot/square that follows the mouse cursor (default)
    #[default]
    CursorDot,
    /// Small stationary window at a fixed screen position
    FixedFloat,
    /// Elongated horizontal bar with waveform visualisation
    Pill,
}

/// Light or dark, for every window
#[derive(Debug, Default, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Appearance {
    System,
    Light,
    #[default]
    Dark,
}

impl Appearance {
    /// The window theme to apply; `None` follows the system.
    pub fn theme(self) -> Option<tauri::Theme> {
        match self {
            Appearance::System => None,
            Appearance::Light => Some(tauri::Theme::Light),
            Appearance::Dark => Some(tauri::Theme::Dark),
        }
    }
}

/// General application settings
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct GeneralConfig {
    /// Show dock icon (macOS)
    pub show_in_dock: bool,
    /// Automatically check for updates on launch
    pub check_for_updates: bool,
    /// Show the floating recording indicator during recording
    pub show_recording_indicator: bool,
    /// Visual style for the recording indicator
    pub indicator_style: IndicatorStyle,
    /// Show native window decorations (Linux). When off, a custom in-app close
    /// button is shown instead. macOS uses native traffic lights regardless.
    #[serde(default = "default_true")]
    pub window_decorations: bool,
    pub appearance: Appearance,
    /// Size of the History and Settings windows' contents, as a percentage.
    pub ui_scale: u16,
    /// Delete history, text and audio, once it is this old. 0 keeps it.
    pub history_max_age_minutes: u64,
    /// App version recorded on the most recent run.
    ///
    /// `None` only on a genuinely fresh install, which is how the first launch
    /// skips the release-notes modal.
    #[serde(default)]
    pub last_run_version: Option<String>,
    /// The version whose release notes the user has already been shown.
    ///
    /// Deliberately NOT `last_run_version`: that one is overwritten on every
    /// launch, so by the time a "what's new"
    /// check ran it would already equal the running version and the modal
    /// would never appear. `None` means never shown — on a fresh install the
    /// app records the running version without showing anything, so a first
    /// run does not open with a changelog nobody asked for.
    #[serde(default)]
    pub whats_new_seen_version: Option<String>,
}

impl Default for GeneralConfig {
    fn default() -> Self {
        Self {
            show_in_dock: false,
            check_for_updates: true,
            show_recording_indicator: true,
            indicator_style: IndicatorStyle::default(),
            window_decorations: true,
            appearance: Appearance::default(),
            ui_scale: 100,
            history_max_age_minutes: 0,
            last_run_version: None,
            whats_new_seen_version: None,
        }
    }
}

/// Recorder window position options
#[derive(Debug, Default, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum RecorderPosition {
    /// Position near the cursor when recording starts
    Cursor,
    /// Position near the tray icon
    TrayIcon,
    /// Top-left corner of the screen
    TopLeft,
    /// Top-right corner of the screen
    #[default]
    TopRight,
    /// Bottom-left corner of the screen
    BottomLeft,
    /// Bottom-right corner of the screen
    BottomRight,
    /// Centre of the screen
    Centre,
}

/// Recorder window configuration
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct RecorderConfig {
    /// Window position preference
    pub position: RecorderPosition,
}

/// Where this device sends its telemetry when the fleet's environment does not
/// say.
///
/// A Dock-launched app inherits no environment, so on a machine the fleet does
/// not configure this pane is the only door. Where
/// `OTEL_EXPORTER_OTLP_ENDPOINT` is set it wins and this section is ignored.
///
/// Empty means unset. `headers_helper` is a *command*, never a header value:
/// the bearer it prints is vended per launch and never lands in this file.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TelemetryConfig {
    /// The collector's OTLP/HTTP base; `/v1/logs` and `/v1/traces` are appended.
    pub endpoint: String,
    /// A command printing a JSON object of header name to header value.
    pub headers_helper: String,
}

/// Recursively merge `patch` into `target` (objects merged key-wise; other values replaced).
///
/// Used by [`patch_config`].
fn merge_json(target: &mut serde_json::Value, patch: &serde_json::Value) {
    match (target, patch) {
        (serde_json::Value::Object(t), serde_json::Value::Object(p)) => {
            for (k, v) in p {
                merge_json(t.entry(k.clone()).or_insert(serde_json::Value::Null), v);
            }
        }
        (t, p) => *t = p.clone(),
    }
}

/// Recursively convert every object key in `value` from camelCase to snake_case.
///
/// The config always serialises to snake_case (no `rename_all` on the structs; the
/// `alias` annotations only add camelCase as a second *input* name). An MCP or HTTP
/// caller that sends `{"apiPort": 8765}` adds a key that serde never matches to
/// `api_port` but also doesn't remove the existing one, so
/// the merged `Value` ends up with both keys and serde errors on "duplicate field".
///
/// Canonicalising before the merge resolves this: every incoming key is
/// normalised to the same form the config serialises to, so the merge updates the
/// existing key in-place. The transform is idempotent (snake_case → snake_case
/// passes through unchanged) and handles nested objects recursively.
///
/// Arrays are also recursed so any array-of-objects config field has its nested
/// object keys canonicalised too.
fn canonicalise_patch_keys(value: serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Object(map) => {
            let new_map = map
                .into_iter()
                .map(|(k, v)| (camel_to_snake(&k), canonicalise_patch_keys(v)))
                .collect();
            serde_json::Value::Object(new_map)
        }
        serde_json::Value::Array(arr) => {
            serde_json::Value::Array(arr.into_iter().map(canonicalise_patch_keys).collect())
        }
        other => other,
    }
}

/// Recursively convert every object key in `value` from snake_case to camelCase.
///
/// The webview's wire shape: the file and every Rust caller stay snake_case, and
/// only what the four commands in [`ipc`] return is camelised. The config holds
/// no user-keyed maps, so every key is a field name and the inverse is exact:
/// `canonicalise_patch_keys(camelise_keys(v)) == v`.
fn camelise_keys(value: serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Object(map) => serde_json::Value::Object(
            map.into_iter()
                .map(|(k, v)| (snake_to_camel(&k), camelise_keys(v)))
                .collect(),
        ),
        serde_json::Value::Array(arr) => {
            serde_json::Value::Array(arr.into_iter().map(camelise_keys).collect())
        }
        other => other,
    }
}

/// Convert a single snake_case identifier to camelCase.
fn snake_to_camel(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut upper_next = false;
    for ch in s.chars() {
        if ch == '_' {
            upper_next = true;
        } else if upper_next {
            out.push(ch.to_ascii_uppercase());
            upper_next = false;
        } else {
            out.push(ch);
        }
    }
    out
}

/// Convert a single camelCase identifier to snake_case.
///
/// Inserts an underscore before each uppercase ASCII letter and lowercases it.
/// All-lowercase and already-snake_case identifiers pass through unchanged.
/// A leading underscore (which would appear if the first char were uppercase)
/// is stripped so inputs like `"URL"` → `"u_r_l"` rather than `"_u_r_l"`.
fn camel_to_snake(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 4);
    for ch in s.chars() {
        if ch.is_ascii_uppercase() {
            out.push('_');
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(ch);
        }
    }
    // A key that starts with an uppercase letter would produce a leading '_';
    // strip it so the result is a valid identifier.
    out.trim_start_matches('_').to_string()
}

/// Get the path to the config file (~/.thoth/config.json)
pub fn get_config_path() -> PathBuf {
    data_dir().join("config.json")
}

/// The Thoth data directory: `~/.thoth`, or `THOTH_DATA_DIR` when set to a
/// non-empty path (tests and relocated data). Every file Thoth keeps lives here.
pub(crate) fn data_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("THOTH_DATA_DIR")
        && !dir.is_empty()
    {
        return PathBuf::from(dir);
    }
    dirs::home_dir()
        .unwrap_or_else(|| {
            tracing::error!("Could not determine home directory, using /tmp");
            PathBuf::from("/tmp")
        })
        .join(".thoth")
}

/// Create the data folder and close it to other users: it holds recordings,
/// transcripts and the command socket.
#[cfg(unix)]
pub(crate) fn make_private(dir: &std::path::Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::create_dir_all(dir)?;
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
}

/// Ensure the config directory exists
fn ensure_config_dir() -> Result<(), String> {
    let dir = data_dir();
    if !dir.exists() {
        fs::create_dir_all(&dir)
            .map_err(|e| format!("Failed to create config directory: {}", e))?;
    }
    Ok(())
}

/// Load configuration from disk
fn load_from_disk() -> Result<Config, String> {
    let path = get_config_path();

    if !path.exists() {
        tracing::info!("Config file not found, using defaults");
        return Ok(Config::default());
    }

    let contents =
        fs::read_to_string(&path).map_err(|e| format!("Failed to read config file: {}", e))?;

    let config: Config =
        serde_json::from_str(&contents).map_err(|e| format!("Failed to parse config: {}", e))?;

    if config.version > CURRENT_VERSION {
        tracing::warn!(
            "Config file is version {} but this build understands up to {}; \
             it is loaded read-only and will not be overwritten",
            config.version,
            CURRENT_VERSION
        );
    }

    // Migrate if needed, and persist the result here — this is the one path that
    // knows the config came off this disk. `migrate_config` itself writes
    // nothing: it is called from tests with a synthetic config, and a write
    // there lands on the user's own settings file.
    let version = config.version;
    let mut migrated = migrate_config(config)?;
    let normalised = normalise_live_selection(&mut migrated.transcription);
    if migrated.version != version {
        save_to_disk(&migrated)?;
    } else if normalised && migrated.version <= CURRENT_VERSION {
        // Not fatal: the in-memory config is already right, and the next
        // successful save writes it.
        let _ = save_to_disk(&migrated);
    }

    Ok(migrated)
}

/// Move a streaming model id out of `model_id` and into `live_words`.
///
/// Releases before live words had the streaming model selected as THE model.
/// Every config that enters the process passes through here: [`load_from_disk`]
/// for the file, [`patch_config`] for every write, which covers the Settings
/// window, MCP and HTTP alike. Returns whether it changed anything.
fn normalise_live_selection(config: &mut TranscriptionConfig) -> bool {
    let streams = config
        .model_id
        .as_deref()
        .is_some_and(crate::transcription::manifest::is_streaming_model_id);
    if streams {
        config.model_id = None;
        config.live_words = true;
    }
    streams
}

/// Save configuration to disk
fn save_to_disk(config: &Config) -> Result<(), String> {
    try_save_to_disk(config).map_err(|e| {
        telemetry::report_error("config_save_failed");
        tracing::error!(target: TELEMETRY_TARGET, error = %e, "config_save_failed");
        e
    })
}

fn try_save_to_disk(config: &Config) -> Result<(), String> {
    ensure_config_dir()?;

    let path = get_config_path();
    // A newer build wrote this file in a shape this one cannot fully read: the
    // fields it did not recognise are defaults in memory, so saving would erase
    // them from the file. Read the version off the disk, not the cache, because
    // `patch_config` stamps `CURRENT_VERSION` onto what it saves.
    if let Some(on_disk) = fs::read_to_string(&path)
        .ok()
        .and_then(|c| serde_json::from_str::<serde_json::Value>(&c).ok())
        .and_then(|v| v.get("version")?.as_u64())
        && on_disk > u64::from(CURRENT_VERSION)
    {
        return Err(format!(
            "Config file is version {on_disk}, newer than this build's version {CURRENT_VERSION}; refusing to overwrite it"
        ));
    }
    let contents = serde_json::to_string_pretty(config)
        .map_err(|e| format!("Failed to serialise config: {}", e))?;

    // Owner-only: it may hold an API key in plaintext.
    desktop_shell::secrets::write_private(&path, contents.as_bytes())
        .map_err(|e| format!("Failed to write config file: {}", e))?;

    tracing::info!(
        "Config saved to disk: device_id={:?}, toggle_recording_alt={:?}",
        config.audio.device_id,
        config.shortcuts.toggle_recording_alt
    );
    Ok(())
}

/// Migrate configuration from older schema versions. Pure: persisting the
/// result belongs to [`load_from_disk`], which is the only caller that knows the
/// config came off the user's disk.
fn migrate_config(mut config: Config) -> Result<Config, String> {
    let original_version = config.version;

    // Apply migrations sequentially
    while config.version < CURRENT_VERSION {
        config = apply_migration(config)?;
    }

    if config.version != original_version {
        tracing::info!(
            "Migrated config from version {} to {}",
            original_version,
            config.version
        );
    }

    Ok(config)
}

/// Apply a single migration step
fn apply_migration(config: Config) -> Result<Config, String> {
    match config.version {
        // Version 0 -> 1: Initial migration (add any new fields)
        0 => {
            let mut migrated = config;
            migrated.version = 1;
            // Future migrations would add field transformations here
            Ok(migrated)
        }
        v => Err(format!("Unknown config version: {}", v)),
    }
}

/// Apply the enhancement config to the global backend singleton.
///
/// Called on startup and after every [`patch_config`], so the in-process backend always reflects persisted config.
pub fn apply_enhancement_backend(enh: &EnhancementConfig) {
    enhancement::configure_backend(
        &enh.backend,
        &enh.ollama_url,
        &enh.openai_compat_url,
        enh.api_key.as_deref(),
    );
}

/// Get the global config instance
fn get_config_instance() -> &'static RwLock<Config> {
    CONFIG.get_or_init(|| {
        let config = load_from_disk().unwrap_or_else(|e| {
            tracing::error!("Failed to load config, using defaults: {}", e);
            telemetry::report_error("config_load_failed");
            tracing::error!(target: TELEMETRY_TARGET, error = %e, "config_load_failed");
            Config::default()
        });
        tracing::info!(
            "Config loaded from disk: device_id={:?}, toggle_recording_alt={:?}",
            config.audio.device_id,
            config.shortcuts.toggle_recording_alt
        );
        RwLock::new(config)
    })
}

// --- IPC Commands ---

/// Get the current configuration
///
/// Returns the current configuration state. The config is cached in memory
/// and loaded from disk on first access.
pub fn get_config() -> Result<Config, Error> {
    Ok(get_config_instance().read().clone())
}

/// Return the built-in default configuration.
///
/// The single definition of every default. The frontend seeds its own defaults
/// from this instead of restating them in TypeScript, which is how
/// `toggle_recording_alt` came to disagree across the two languages from
/// February 2026 onward (#127). See the "Single source of truth" rule in
/// `.claude/CLAUDE.md`.
///
/// This reads nothing from disk and mutates nothing — it is `Config::default()`.
pub fn get_default_config() -> Config {
    Config::default()
}

/// Apply a partial update to the live config: the one write path.
///
/// `patch` is a JSON object of only the fields to change. Keys are canonicalised
/// to snake_case, merged onto the current document and deserialised, so a caller
/// whose copy lags a change made elsewhere (tray, shortcut, HTTP, MCP) cannot
/// overwrite what it never named. Disk is written before memory; the lock is
/// held throughout so two patches cannot lose each other's update.
pub fn patch_config(patch: serde_json::Value) -> Result<Config, Error> {
    let mut cached = get_config_instance().write();
    let mut doc = serde_json::to_value(&*cached)
        .map_err(|e| Error::Other(format!("Failed to serialise config: {e}")))?;
    merge_json(&mut doc, &canonicalise_patch_keys(patch));
    let mut next: Config =
        serde_json::from_value(doc).map_err(|e| Error::InvalidPatch(e.to_string()))?;
    next.version = CURRENT_VERSION;
    normalise_live_selection(&mut next.transcription);

    save_to_disk(&next)?;
    *cached = next.clone();
    drop(cached);

    apply_enhancement_backend(&next.enhancement);
    Ok(next)
}

/// Set or clear the enhancement API key.
///
/// The frontend's generic save never sends the key; an explicit user action
/// goes through here.
///
/// Pass `Some(key)` to store a new key, `None` to clear it.
#[tauri::command]
pub fn set_enhancement_api_key(key: Option<String>) -> Result<(), Error> {
    let mut cached = get_config_instance().write();
    cached.enhancement.api_key = key;
    save_to_disk(&cached)?;
    tracing::info!(
        "Enhancement API key {}",
        if cached.enhancement.api_key.is_some() {
            "updated"
        } else {
            "cleared"
        }
    );
    Ok(())
}

/// Record the running binary's version as `last_run_version`, persisting only
/// when it changed. A fresh install is told apart by this field being absent.
///
pub fn record_last_run_version(version: &str) -> Result<(), Error> {
    let mut cached = get_config_instance().write();
    if cached.general.last_run_version.as_deref() == Some(version) {
        return Ok(()); // unchanged — no write
    }
    cached.general.last_run_version = Some(version.to_string());
    save_to_disk(&cached).map_err(Into::into)
}

/// Record that a version's release notes have been shown (#113).
///
/// Writes nothing when the version is already recorded.
pub fn record_whats_new_seen(version: &str) -> Result<(), Error> {
    let mut cached = get_config_instance().write();
    if cached.general.whats_new_seen_version.as_deref() == Some(version) {
        return Ok(()); // unchanged — no write
    }
    cached.general.whats_new_seen_version = Some(version.to_string());
    save_to_disk(&cached).map_err(Into::into)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex as StdMutex;

    /// Serialises tests that mutate the shared CONFIG singleton so they cannot
    /// interleave under parallel test execution. Every test that calls
    /// `get_config_instance()` and writes to it must hold this guard for its
    /// full lifetime.
    static CONFIG_TEST_LOCK: StdMutex<()> = StdMutex::new(());

    #[test]
    fn test_default_config_has_current_version() {
        let config = Config::default();
        assert_eq!(config.version, CURRENT_VERSION);
    }

    #[test]
    fn test_config_serialisation_roundtrip() {
        let config = Config::default();
        let json = serde_json::to_string(&config).unwrap();
        let deserialised: Config = serde_json::from_str(&json).unwrap();

        assert_eq!(deserialised.version, config.version);
        assert_eq!(deserialised.audio.sample_rate, config.audio.sample_rate);
        assert_eq!(
            deserialised.shortcuts.toggle_recording,
            config.shortcuts.toggle_recording
        );
        assert_eq!(deserialised.enhancement.model, config.enhancement.model);
    }

    #[test]
    fn test_audio_config_defaults() {
        let audio = AudioConfig::default();
        assert_eq!(audio.device_id, None);
        assert_eq!(audio.sample_rate, 16000);
        assert!(audio.play_sounds);
    }

    #[test]
    fn test_transcription_config_defaults() {
        let transcription = TranscriptionConfig::default();
        assert!(!transcription.auto_copy);
        assert!(transcription.auto_paste);
        assert!(transcription.dictation_cleanup);
    }

    #[test]
    fn config_without_dictation_cleanup_reads_on_and_off_is_kept() {
        let old: TranscriptionConfig = serde_json::from_str(r#"{"auto_copy": true}"#).unwrap();
        assert!(old.dictation_cleanup);

        let off: TranscriptionConfig =
            serde_json::from_str(r#"{"dictation_cleanup": false}"#).unwrap();
        assert!(!off.dictation_cleanup);
    }

    /// A config written before `transcription.language` was removed (#102) must
    /// still load, with the stale key ignored rather than failing the parse.
    ///
    /// This holds because `Config` does not set `deny_unknown_fields`. The test
    /// exists so that adding it later cannot silently break every existing
    /// install's config on upgrade.
    #[test]
    fn stale_language_key_is_ignored_not_fatal() {
        let json = r#"{
            "language": "de",
            "auto_copy": true,
            "auto_paste": false
        }"#;

        let parsed: TranscriptionConfig =
            serde_json::from_str(json).expect("a stale language key must not fail the parse");

        // The rest of the object still round-trips.
        assert!(parsed.auto_copy);
        assert!(!parsed.auto_paste);
    }

    #[test]
    fn test_shortcut_config_defaults() {
        let shortcuts = ShortcutConfig::default();
        assert_eq!(shortcuts.toggle_recording, default_toggle_recording());
        if cfg!(target_os = "macos") {
            assert_eq!(shortcuts.toggle_recording, "ShiftRight");
        } else {
            assert_eq!(shortcuts.toggle_recording, "F13");
        }
        assert_eq!(
            shortcuts.toggle_recording_alt,
            Some("CommandOrControl+Shift+Space".to_string())
        );
        assert_eq!(shortcuts.copy_last, Some("F14".to_string()));
        assert_eq!(shortcuts.toggle_enhancement, None);
        assert_eq!(
            shortcuts.open_history,
            Some("CommandOrControl+Shift+H".to_string())
        );
        assert_eq!(shortcuts.recording_mode, RecordingMode::Toggle);
    }

    /// `get_default_config` is the frontend's only source of defaults, so it must
    /// agree with `Config::default()` rather than drifting into its own values.
    #[test]
    fn get_default_config_returns_the_real_defaults() {
        let defaults = get_default_config();
        let expected = ShortcutConfig::default();
        assert_eq!(
            defaults.shortcuts.toggle_recording,
            expected.toggle_recording
        );
        assert_eq!(
            defaults.shortcuts.toggle_recording_alt,
            expected.toggle_recording_alt
        );
        assert_eq!(defaults.shortcuts.copy_last, expected.copy_last);
        assert_eq!(
            defaults.shortcuts.toggle_recording_alt,
            Some("CommandOrControl+Shift+Space".to_string())
        );
    }

    /// The TypeScript placeholder must not restate the shortcut defaults.
    ///
    /// `toggle_recording_alt` was defined in both languages with different values
    /// from February 2026 (#127): Rust said `ShiftRight`, TypeScript said
    /// `CommandOrControl+Shift+Space`. Because `ShortcutConfig` carries
    /// `#[serde(default)]`, the Rust value filled the field and won on every
    /// write, so users got a binding the UI never advertised.
    ///
    /// The fix is that the frontend reads defaults from `get_default_config`.
    /// This test fails if a hardcoded copy creeps back into the placeholder,
    /// which is the only way the two can diverge again. It asserts the *absence*
    /// of a second definition rather than comparing two copies, because the point
    /// is that there is exactly one.
    #[test]
    fn shortcut_defaults_match_typescript() {
        let ts_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../src/lib/stores/config.svelte.ts");
        let source = std::fs::read_to_string(&ts_path)
            .unwrap_or_else(|e| panic!("cannot read {}: {e}", ts_path.display()));

        // Isolate the shortcuts block of getDefaultConfig()'s return value.
        //
        // Anchor on the function first: `    shortcuts: {` also appears in
        // parseConfig()'s mapper, which is earlier in the file and contains only
        // `raw.shortcuts.*` reads. Searching the whole file finds that block and
        // the assertion passes vacuously no matter what the defaults say.
        let fn_start = source
            .find("function getDefaultConfig()")
            .expect("getDefaultConfig() not found — update this test");
        let rest = &source[fn_start..];
        let start = rest
            .find("shortcuts: {")
            .expect("getDefaultConfig() no longer has a shortcuts block — update this test");
        let end = rest[start..]
            .find("},")
            .expect("unterminated shortcuts block")
            + start;
        let block = &rest[start..end];

        let defaults = ShortcutConfig::default();
        let real_values = [
            defaults.toggle_recording.clone(),
            defaults.toggle_recording_alt.clone().unwrap_or_default(),
            defaults.copy_last.clone().unwrap_or_default(),
            defaults.open_history.clone().unwrap_or_default(),
        ];

        for value in real_values.iter().filter(|v| !v.is_empty()) {
            assert!(
                !block.contains(value.as_str()),
                "src/lib/stores/config.svelte.ts restates the shortcut default {value:?}.\n\
                 Shortcut defaults have exactly one definition: ShortcutConfig::default() \
                 in this file, reached from the frontend via get_default_config().\n\
                 Remove the hardcoded value — see the single-source-of-truth rule in \
                 .claude/CLAUDE.md."
            );
        }

        // The numeric defaults need the same guard as the string ones: a number
        // that happens to match reads as harmless and is exactly how the
        // shortcut defaults drifted for eight months (#127).
        let numeric = format!("{:?}", defaults.hands_free_silence_secs);
        assert!(
            !block.contains(&numeric),
            "src/lib/stores/config.svelte.ts restates the hands-free silence default \
             {numeric}. It has one definition, ShortcutConfig::default() in this file, \
             and reaches the frontend via get_default_config(); the placeholder in that \
             block must be a value that is deliberately NOT the default."
        );
    }

    /// The TypeScript transcription placeholder must match
    /// `TranscriptionConfig::default()`.
    ///
    /// `getDefaultConfig()` in config.svelte.ts needs type-complete values for
    /// the instant before `get_config` resolves, and a boolean has no inert
    /// form the way a shortcut string does — so this copy is guarded rather
    /// than removed. Any filter default that drifts fails this test.
    #[test]
    fn transcription_defaults_match_typescript() {
        let ts_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../src/lib/stores/config.svelte.ts");
        let source = std::fs::read_to_string(&ts_path)
            .unwrap_or_else(|e| panic!("cannot read {}: {e}", ts_path.display()));

        // Anchor on the function first: `transcription: {` also appears in
        // parseConfig()'s mapper, which is earlier in the file.
        let fn_start = source
            .find("function getDefaultConfig()")
            .expect("getDefaultConfig() not found — update this test");
        let rest = &source[fn_start..];
        let start = rest
            .find("transcription: {")
            .expect("getDefaultConfig() no longer has a transcription block — update this test");
        let end = rest[start..]
            .find("},")
            .expect("unterminated transcription block")
            + start;
        let block = &rest[start..end];

        let defaults = TranscriptionConfig::default();
        let filter_fields = [
            ("normaliseWhitespace", defaults.normalise_whitespace),
            ("cleanupPunctuation", defaults.cleanup_punctuation),
            ("sentenceCase", defaults.sentence_case),
            ("dictationCleanup", defaults.dictation_cleanup),
            (
                "voiceFormattingCommands",
                defaults.voice_formatting_commands,
            ),
        ];
        for (field, value) in filter_fields {
            let literal = format!("{field}: {value}");
            assert!(
                block.contains(&literal),
                "src/lib/stores/config.svelte.ts does not carry `{literal}` in its \
                 transcription placeholder, but TranscriptionConfig::default() sets \
                 {field} to {value}. The placeholder is a guarded copy of the Rust \
                 defaults — update it to match, or the Settings UI advertises \
                 defaults the backend does not hold."
            );
        }
    }

    /// The TypeScript publish placeholder must match `PublishConfig::default()`.
    ///
    /// Same drift shape as `transcription_defaults_match_typescript`: the
    /// placeholder in `getDefaultConfig()` is a guarded copy, not a free one.
    /// The strings are inert empty (their default and their inert form agree);
    /// the boolean is the one that can silently disagree, so it is checked
    /// against the Rust default rather than a restated literal.
    #[test]
    fn publish_defaults_match_typescript() {
        let defaults = PublishConfig::default();
        assert!(
            !defaults.enabled,
            "PublishConfig::default() turned publishing on — the off-by-default contract \
             (and the TypeScript placeholder with it) must change deliberately, \
             not by a default flip"
        );
        assert!(
            defaults.url.is_empty() && defaults.username.is_empty(),
            "PublishConfig::default() carries a non-empty url/username — the \
             TypeScript placeholder asserts they are inert empty"
        );

        let ts_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../src/lib/stores/config.svelte.ts");
        let source = std::fs::read_to_string(&ts_path)
            .unwrap_or_else(|e| panic!("cannot read {}: {e}", ts_path.display()));

        // Anchor on the function first: `publish: {` also appears in
        // parseConfig()'s mapper, which is earlier in the file.
        let fn_start = source
            .find("function getDefaultConfig()")
            .expect("getDefaultConfig() not found — update this test");
        let rest = &source[fn_start..];
        let start = rest
            .find("publish: {")
            .expect("getDefaultConfig() no longer has a publish block — update this test");
        let end = rest[start..]
            .find("},")
            .expect("unterminated publish block")
            + start;
        let block = &rest[start..end];

        for literal in ["enabled: false", "url: ''", "username: ''"] {
            assert!(
                block.contains(literal),
                "src/lib/stores/config.svelte.ts does not carry `{literal}` in its publish \
                 placeholder, but PublishConfig::default() is off with empty url and \
                 username. The placeholder is a guarded copy of the Rust defaults — \
                 update it to match."
            );
        }
    }

    #[test]
    fn appearance_defaults_to_dark_and_reads_lowercase() {
        let general: GeneralConfig = serde_json::from_str("{}").unwrap();
        assert_eq!(general.appearance, Appearance::Dark);
        let general: GeneralConfig = serde_json::from_str(r#"{"appearance": "system"}"#).unwrap();
        assert_eq!(general.appearance, Appearance::System);
    }

    #[test]
    fn test_enhancement_config_defaults() {
        let enhancement = EnhancementConfig::default();
        assert!(!enhancement.enabled);
        assert_eq!(enhancement.model, "llama3.2");
        assert_eq!(enhancement.prompt_id, "fix-grammar");
        assert_eq!(enhancement.ollama_url, "http://localhost:11434");
    }

    #[test]
    fn test_general_config_defaults() {
        let general = GeneralConfig::default();
        assert!(!general.show_in_dock);
    }

    #[test]
    fn test_recorder_config_defaults() {
        let recorder = RecorderConfig::default();
        assert_eq!(recorder.position, RecorderPosition::TopRight);
    }

    #[test]
    fn test_recorder_position_serialisation() {
        let positions = vec![
            (RecorderPosition::Cursor, "\"cursor\""),
            (RecorderPosition::TrayIcon, "\"tray-icon\""),
            (RecorderPosition::TopLeft, "\"top-left\""),
            (RecorderPosition::TopRight, "\"top-right\""),
            (RecorderPosition::BottomLeft, "\"bottom-left\""),
            (RecorderPosition::BottomRight, "\"bottom-right\""),
            (RecorderPosition::Centre, "\"centre\""),
        ];

        for (position, expected_json) in positions {
            let json = serde_json::to_string(&position).unwrap();
            assert_eq!(json, expected_json);

            let parsed: RecorderPosition = serde_json::from_str(&json).unwrap();
            assert_eq!(parsed, position);
        }
    }

    #[test]
    fn test_partial_config_deserialisation() {
        // Config should use defaults for missing fields
        let json = r#"{"version": 1, "audio": {"sample_rate": 48000}}"#;
        let config: Config = serde_json::from_str(json).unwrap();

        assert_eq!(config.version, 1);
        assert_eq!(config.audio.sample_rate, 48000);
        assert_eq!(config.audio.device_id, None); // Default
    }

    #[test]
    fn test_migration_from_version_0() {
        let old_config = Config {
            version: 0,
            ..Default::default()
        };

        let migrated = migrate_config(old_config).unwrap();
        assert_eq!(migrated.version, CURRENT_VERSION);
    }

    /// `migrate_config` used to save its result, so this very test — which hands
    /// it a synthetic version-0 `Config::default()` — wrote defaults over the
    /// developer's own `~/.thoth/config.json`, silently losing their device,
    /// model and shortcuts on every `cargo test`.
    #[test]
    fn migrating_a_synthetic_config_does_not_touch_the_real_config_file() {
        let _guard = CONFIG_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let path = get_config_path();
        let before = fs::read(&path).ok();

        migrate_config(Config {
            version: 0,
            ..Default::default()
        })
        .unwrap();

        assert_eq!(
            fs::read(&path).ok(),
            before,
            "{} was written",
            path.display()
        );
    }

    // =========================================================================
    // Additional config tests
    // =========================================================================

    #[test]
    fn test_recording_mode_serialisation() {
        assert_eq!(
            serde_json::to_string(&RecordingMode::Toggle).unwrap(),
            "\"toggle\""
        );
        assert_eq!(
            serde_json::to_string(&RecordingMode::HandsFree).unwrap(),
            "\"hands_free\""
        );
        assert_eq!(
            serde_json::to_string(&RecordingMode::HoldToRecord).unwrap(),
            "\"hold_to_record\""
        );
    }

    #[test]
    fn test_recording_mode_deserialisation() {
        assert_eq!(
            serde_json::from_str::<RecordingMode>("\"toggle\"").unwrap(),
            RecordingMode::Toggle
        );
        assert_eq!(
            serde_json::from_str::<RecordingMode>("\"hands_free\"").unwrap(),
            RecordingMode::HandsFree
        );
        assert_eq!(
            serde_json::from_str::<RecordingMode>("\"hold_to_record\"").unwrap(),
            RecordingMode::HoldToRecord
        );
    }

    #[serial_test::serial]
    #[test]
    fn test_config_path_format() {
        let path = get_config_path();
        let path_str = path.to_string_lossy();

        // Should be in .thoth directory
        assert!(path_str.contains(".thoth"));
        // Should be named config.json
        assert!(path_str.ends_with("config.json"));
    }

    #[test]
    fn test_full_config_serialisation_roundtrip() {
        let config = Config {
            version: CURRENT_VERSION,
            audio: AudioConfig {
                fade_while_recording: false,
                device_id: Some("test-device".to_string()),
                sample_rate: 44100,
                play_sounds: false,
                sound_volume: 1.0,
                warm_stream: true,
            },
            transcription: TranscriptionConfig {
                model_id: Some("test-model".to_string()),
                live_words: true,
                auto_copy: false,
                auto_paste: true,
                auto_submit: AutoSubmit::Off,
                normalise_whitespace: true,
                cleanup_punctuation: true,
                sentence_case: false,
                voice_formatting_commands: true,
                dictation_cleanup: true,
                vocabulary_bias: false,
                typing_tool: TypingTool::Ydotool,
                model_idle_unload_secs: Some(900),
            },
            shortcuts: ShortcutConfig {
                cancel_recording: None,
                toggle_recording: "F12".to_string(),
                toggle_recording_alt: None,
                copy_last: None,
                toggle_enhancement: None,
                open_history: None,
                recording_mode: RecordingMode::HandsFree,
                hands_free_silence_secs: 3.5,
            },
            enhancement: EnhancementConfig {
                enabled: true,
                model: "mistral".to_string(),
                prompt_id: "custom".to_string(),
                ollama_url: "http://custom:8080".to_string(),
                backend: "openai_compat".to_string(),
                openai_compat_url: "http://localhost:1234".to_string(),
                api_key: Some("sk-test".to_string()),
            },
            general: GeneralConfig {
                history_max_age_minutes: 0,
                show_in_dock: true,
                check_for_updates: true,
                show_recording_indicator: true,
                indicator_style: IndicatorStyle::CursorDot,
                window_decorations: true,
                appearance: Appearance::Light,
                ui_scale: 90,
                last_run_version: None,
                whats_new_seen_version: Some("2026.6.6".to_string()),
            },
            recorder: RecorderConfig {
                position: RecorderPosition::Centre,
            },
            integrations: IntegrationsConfig::default(),
            telemetry: TelemetryConfig {
                endpoint: "https://otlp.example".to_string(),
                headers_helper: "print-headers otlp".to_string(),
            },
            publish: PublishConfig::default(),
            external_dictionary: ExternalDictionaryConfig::default(),
            meetings: MeetingsConfig::default(),
        };

        let json = serde_json::to_string_pretty(&config).unwrap();
        let restored: Config = serde_json::from_str(&json).unwrap();

        // Verify all fields were preserved
        assert_eq!(restored.audio.device_id, Some("test-device".to_string()));
        assert_eq!(restored.audio.sample_rate, 44100);
        assert!(!restored.audio.play_sounds);

        assert!(!restored.transcription.auto_copy);
        assert_eq!(restored.transcription.typing_tool, TypingTool::Ydotool);

        assert_eq!(restored.shortcuts.toggle_recording, "F12");
        assert!(restored.shortcuts.toggle_recording_alt.is_none());
        assert_eq!(restored.shortcuts.recording_mode, RecordingMode::HandsFree);
        assert_eq!(restored.shortcuts.hands_free_silence_secs, 3.5);

        assert!(restored.enhancement.enabled);
        assert_eq!(restored.enhancement.model, "mistral");

        assert!(restored.general.show_in_dock);
        assert_eq!(
            restored.general.whats_new_seen_version.as_deref(),
            Some("2026.6.6")
        );

        assert_eq!(restored.recorder.position, RecorderPosition::Centre);

        assert_eq!(restored.telemetry.endpoint, "https://otlp.example");
        assert_eq!(restored.telemetry.headers_helper, "print-headers otlp");
    }

    #[test]
    fn test_config_unknown_fields_ignored() {
        // JSON with extra unknown fields should still parse
        let json = r#"{
            "version": 1,
            "unknown_field": "should be ignored",
            "audio": {"sample_rate": 16000, "extra": true}
        }"#;

        let config: Config = serde_json::from_str(json).unwrap();
        assert_eq!(config.version, 1);
        assert_eq!(config.audio.sample_rate, 16000);
    }

    #[test]
    fn test_apply_migration_unknown_version() {
        let future_config = Config {
            version: 999,
            ..Default::default()
        };

        let result = apply_migration(future_config);
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("Unknown config version"));
    }

    #[test]
    fn test_audio_config_custom_values() {
        let audio = AudioConfig {
            fade_while_recording: false,
            device_id: Some("custom-mic".to_string()),
            sample_rate: 48000,
            play_sounds: false,
            sound_volume: 1.0,
            warm_stream: false,
        };

        assert_eq!(audio.device_id, Some("custom-mic".to_string()));
        assert_eq!(audio.sample_rate, 48000);
        assert!(!audio.play_sounds);
    }

    #[test]
    fn test_enhancement_config_custom_ollama_url() {
        let enhancement = EnhancementConfig {
            enabled: true,
            model: "custom-model".to_string(),
            prompt_id: "summarise".to_string(),
            ollama_url: "http://192.168.1.100:11434".to_string(),
            ..Default::default()
        };

        assert!(enhancement.enabled);
        assert_eq!(enhancement.ollama_url, "http://192.168.1.100:11434");
    }

    // =========================================================================
    // OpenAI-compat provider field tests
    // =========================================================================

    #[test]
    fn test_enhancement_config_new_fields_roundtrip() {
        let enh = EnhancementConfig {
            enabled: true,
            model: "mistral".to_string(),
            prompt_id: "fix-grammar".to_string(),
            ollama_url: "http://localhost:11434".to_string(),
            backend: "openai_compat".to_string(),
            openai_compat_url: "http://localhost:1234".to_string(),
            api_key: Some("test-key".to_string()),
        };

        let json = serde_json::to_string(&enh).unwrap();
        let restored: EnhancementConfig = serde_json::from_str(&json).unwrap();

        assert_eq!(restored.backend, "openai_compat");
        assert_eq!(restored.openai_compat_url, "http://localhost:1234");
        assert_eq!(restored.api_key, Some("test-key".to_string()));
    }

    #[test]
    fn test_enhancement_config_new_fields_snake_case_deserialise() {
        // The JSON uses snake_case (as serialised by the Rust backend; no camelCase mapping)
        let json = r#"{
            "enabled": false,
            "model": "llama3.2",
            "prompt_id": "fix-grammar",
            "ollama_url": "http://localhost:11434",
            "backend": "openai_compat",
            "openai_compat_url": "http://lm-studio:1234",
            "api_key": "sk-test"
        }"#;

        let enh: EnhancementConfig = serde_json::from_str(json).unwrap();
        assert_eq!(enh.backend, "openai_compat");
        assert_eq!(enh.openai_compat_url, "http://lm-studio:1234");
        assert_eq!(enh.api_key, Some("sk-test".to_string()));
    }

    #[test]
    fn test_old_config_without_new_fields_uses_defaults() {
        // A config JSON that predates the new fields should parse cleanly,
        // with the new fields taking their defaults.
        let json = r#"{
            "version": 1,
            "enhancement": {
                "enabled": false,
                "model": "llama3.2",
                "prompt_id": "fix-grammar",
                "ollama_url": "http://localhost:11434"
            }
        }"#;

        let config: Config = serde_json::from_str(json).unwrap();
        assert_eq!(config.enhancement.backend, "ollama");
        assert_eq!(
            config.enhancement.openai_compat_url,
            "http://localhost:1234"
        );
        assert_eq!(config.enhancement.api_key, None);
        // Old field preserved
        assert_eq!(config.enhancement.ollama_url, "http://localhost:11434");
    }

    // =========================================================================
    // canonicalise_patch_keys / merge_json tests (Bug 1 + Bug 2)
    // =========================================================================

    #[test]
    fn test_camel_to_snake_identity_on_snake_case() {
        // Already-snake_case keys must pass through unchanged (idempotent).
        for key in &[
            "api_enabled",
            "api_port",
            "mcp_enabled",
            "hands_free_silence_secs",
        ] {
            assert_eq!(
                camel_to_snake(key),
                *key,
                "snake_case key must be unchanged: {key}"
            );
        }
    }

    #[test]
    fn test_camel_to_snake_converts_known_field_aliases() {
        // Every field that carries a camelCase alias must round-trip to exactly the
        // snake_case canonical name that serde serialises it as.
        let pairs = [
            ("apiEnabled", "api_enabled"),
            ("apiPort", "api_port"),
            ("mcpEnabled", "mcp_enabled"),
            ("handsFreeSilenceSecs", "hands_free_silence_secs"),
            ("whatsNewSeenVersion", "whats_new_seen_version"),
        ];
        for (camel, snake) in pairs {
            assert_eq!(
                camel_to_snake(camel),
                snake,
                "camelCase alias {camel} must convert to {snake}"
            );
        }
    }

    #[test]
    fn test_canonicalise_patch_keys_flat_camel_patch() {
        // A flat camelCase patch must deserialise successfully after canonicalisation.
        let patch_json = serde_json::json!({
            "apiEnabled": true,
            "apiPort": 8765_u16,
            "mcpEnabled": false
        });
        let canon = canonicalise_patch_keys(patch_json);
        // Keys must now be snake_case.
        let obj = canon.as_object().unwrap();
        assert!(obj.contains_key("api_enabled"), "key canonicalised");
        assert!(obj.contains_key("api_port"), "key canonicalised");
        assert!(obj.contains_key("mcp_enabled"), "key canonicalised");
        assert!(!obj.contains_key("apiEnabled"), "old key removed");
    }

    #[test]
    fn test_canonicalise_patch_keys_nested_camel_patch() {
        // Nested camelCase patch (e.g. {"integrations": {"apiPort": 8765}})
        // must be fully canonicalised.
        let patch_json = serde_json::json!({
            "integrations": {
                "apiPort": 8765_u16,
                "mcpEnabled": false
            }
        });
        let canon = canonicalise_patch_keys(patch_json);
        let integrations = canon.get("integrations").unwrap().as_object().unwrap();
        assert!(integrations.contains_key("api_port"));
        assert!(integrations.contains_key("mcp_enabled"));
        assert!(!integrations.contains_key("apiPort"));
    }

    #[test]
    fn test_camel_patch_merges_and_deserialises_without_duplicate_field_error() {
        // Simulates Bug 1: a camelCase MCP patch must merge onto the serialised config
        // and deserialise back to Config without a "duplicate field" error.
        let current_cfg = Config::default();
        let mut current_val = serde_json::to_value(&current_cfg).unwrap();

        let patch = serde_json::json!({ "integrations": { "apiPort": 9100_u16 } });
        let patch = canonicalise_patch_keys(patch);
        merge_json(&mut current_val, &patch);

        let result: Result<Config, _> = serde_json::from_value(current_val);
        assert!(
            result.is_ok(),
            "camelCase patch must deserialise without error: {:?}",
            result.err()
        );
        assert_eq!(result.unwrap().integrations.api_port, 9100);
    }

    #[test]
    fn test_snake_patch_merges_and_deserialises_correctly() {
        // snake_case patch must also work (idempotent canonicalisation).
        let current_cfg = Config::default();
        let mut current_val = serde_json::to_value(&current_cfg).unwrap();

        let patch = serde_json::json!({ "integrations": { "api_port": 9101_u16 } });
        let patch = canonicalise_patch_keys(patch);
        merge_json(&mut current_val, &patch);

        let result: Result<Config, _> = serde_json::from_value(current_val);
        assert!(
            result.is_ok(),
            "snake_case patch must deserialise: {:?}",
            result.err()
        );
        assert_eq!(result.unwrap().integrations.api_port, 9101);
    }

    #[test]
    fn test_missing_integrations_keys_take_the_documented_default() {
        // A config saved before `mcp_enabled` existed must load with MCP on
        // (docs/automation.md: default ON), not bool::default().
        let cfg: Config = serde_json::from_str(r#"{"integrations":{"api_port":8765}}"#).unwrap();
        assert!(
            cfg.integrations.mcp_enabled,
            "missing mcp_enabled defaulted off"
        );
        assert!(
            cfg.integrations.api_enabled,
            "missing api_enabled defaulted off"
        );

        // An explicit false stays false.
        let cfg: Config =
            serde_json::from_str(r#"{"integrations":{"api_enabled":false,"mcp_enabled":false}}"#)
                .unwrap();
        assert!(!cfg.integrations.mcp_enabled);
        assert!(!cfg.integrations.api_enabled);
    }

    #[test]
    fn test_partial_patch_preserves_untouched_fields() {
        // Simulates Bug 2: a partial patch that only sets one field must leave all
        // other fields at their prior values.
        let mut prior = Config::default();
        prior.integrations.api_port = 9102;
        prior.integrations.mcp_enabled = false;

        let mut current_val = serde_json::to_value(&prior).unwrap();

        // Patch only changes api_enabled; api_port and mcp_enabled must survive.
        let patch = serde_json::json!({ "integrations": { "apiEnabled": false } });
        let patch = canonicalise_patch_keys(patch);
        merge_json(&mut current_val, &patch);

        let result: Config = serde_json::from_value(current_val).unwrap();
        assert!(
            !result.integrations.api_enabled,
            "patched field must be set"
        );
        assert_eq!(
            result.integrations.api_port, 9102,
            "unpatched field must be preserved"
        );
        assert!(
            !result.integrations.mcp_enabled,
            "unpatched field must be preserved"
        );
    }

    #[test]
    fn test_config_ignores_retired_logging_block() {
        // A config.json written by an older build still carries the whole
        // `logging` block — retention, the Loki URL, the token. Nothing reads
        // those keys any more, and serde's default is to ignore unknown fields
        // (no `deny_unknown_fields` anywhere in this file), so the file must
        // still load rather than failing the user into a default config.
        let json = r#"{
            "version": 1,
            "logging": {
                "local_retention_days": 14,
                "remote_enabled": true,
                "loki_url": "http://loki:3100",
                "loki_auth": "Bearer glsa_whatever",
                "loki_tenant": "org1",
                "loki_labels": [["env", "prod"]],
                "telemetry_level": "debug"
            },
            "integrations": { "api_port": 9103 }
        }"#;
        let config: Config = serde_json::from_str(json).expect("retired keys must be ignored");
        assert_eq!(config.integrations.api_port, 9103);
    }

    /// Isolated data dir so `patch_config` writes to a temp file, not `~/.thoth`.
    struct TempDataDir(#[allow(dead_code)] tempfile::TempDir);

    impl Drop for TempDataDir {
        fn drop(&mut self) {
            // SAFETY: only `#[serial]` tests touch THOTH_DATA_DIR.
            unsafe { std::env::remove_var("THOTH_DATA_DIR") };
        }
    }

    fn with_temp_data_dir() -> TempDataDir {
        let dir = tempfile::tempdir().unwrap();
        // SAFETY: only `#[serial]` tests touch THOTH_DATA_DIR.
        unsafe { std::env::set_var("THOTH_DATA_DIR", dir.path()) };
        TempDataDir(dir)
    }

    #[serial_test::serial]
    #[test]
    fn patch_config_changes_only_what_it_names() {
        let _guard = CONFIG_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _dir = with_temp_data_dir();
        *get_config_instance().write() = Config::default();

        let out = patch_config(serde_json::json!({ "general": { "showInDock": true } })).unwrap();
        assert!(out.general.show_in_dock);
        let expected = Config {
            general: GeneralConfig {
                show_in_dock: true,
                ..Config::default().general
            },
            ..Config::default()
        };
        assert_eq!(
            serde_json::to_value(&out).unwrap(),
            serde_json::to_value(&expected).unwrap()
        );
        assert!(get_config().unwrap().general.show_in_dock);
    }

    #[serial_test::serial]
    #[test]
    fn a_patch_omitting_a_field_the_tray_changed_leaves_the_tray_value() {
        let _guard = CONFIG_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _dir = with_temp_data_dir();
        *get_config_instance().write() = Config::default();

        patch_config(serde_json::json!({
            "audio": { "device_id": "tray-mic" },
            "enhancement": { "prompt_id": "tray-prompt" }
        }))
        .unwrap();
        // The webview's stale save names neither field.
        let out = patch_config(serde_json::json!({ "audio": { "play_sounds": false } })).unwrap();
        assert_eq!(out.audio.device_id.as_deref(), Some("tray-mic"));
        assert_eq!(out.enhancement.prompt_id, "tray-prompt");
        assert!(!out.audio.play_sounds);
    }

    #[serial_test::serial]
    #[test]
    fn a_patch_can_reset_a_field_to_its_default_or_null() {
        let _guard = CONFIG_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _dir = with_temp_data_dir();
        *get_config_instance().write() = Config::default();

        patch_config(serde_json::json!({
            "audio": { "device_id": "mic" },
            "shortcuts": { "toggle_recording_alt": "ShiftRight" }
        }))
        .unwrap();
        let default_alt = Config::default().shortcuts.toggle_recording_alt;
        let out = patch_config(serde_json::json!({
            "audio": { "device_id": null },
            "shortcuts": { "toggle_recording_alt": default_alt }
        }))
        .unwrap();
        assert_eq!(out.audio.device_id, None);
        assert_eq!(out.shortcuts.toggle_recording_alt, default_alt);
    }

    #[cfg(unix)]
    #[test]
    fn the_data_folder_is_closed_to_other_users() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join(".thoth");
        std::fs::create_dir(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        make_private(&dir).unwrap();
        let mode = std::fs::metadata(&dir).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
    }

    const STREAMING_ID: &str = "nemotron-speech-streaming-en-0.6b-560ms-int8";

    #[test]
    fn config_without_live_words_reads_off_and_on_is_kept() {
        let old: TranscriptionConfig = serde_json::from_str(r#"{"auto_copy": true}"#).unwrap();
        assert!(!old.live_words);

        let on: TranscriptionConfig = serde_json::from_str(r#"{"live_words": true}"#).unwrap();
        assert!(on.live_words);
    }

    #[test]
    fn only_a_streaming_model_id_is_moved_to_live_words() {
        let mut other = TranscriptionConfig {
            model_id: Some("ggml-large-v3-turbo".into()),
            ..TranscriptionConfig::default()
        };
        assert!(!normalise_live_selection(&mut other));
        assert_eq!(other.model_id.as_deref(), Some("ggml-large-v3-turbo"));
        assert!(!other.live_words);

        let mut streaming = TranscriptionConfig {
            model_id: Some(STREAMING_ID.into()),
            ..TranscriptionConfig::default()
        };
        assert!(normalise_live_selection(&mut streaming));
        assert_eq!(streaming.model_id, None);
        assert!(streaming.live_words);
    }

    #[serial_test::serial]
    #[test]
    fn a_config_file_selecting_the_streaming_model_loads_as_live_words() {
        let _guard = CONFIG_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _dir = with_temp_data_dir();
        let mut on_disk = serde_json::to_value(Config::default()).unwrap();
        on_disk["transcription"]["model_id"] = serde_json::json!(STREAMING_ID);
        fs::write(get_config_path(), on_disk.to_string()).unwrap();

        let loaded = load_from_disk().unwrap();
        assert_eq!(loaded.transcription.model_id, None);
        assert!(loaded.transcription.live_words);

        let rewritten: Config =
            serde_json::from_str(&fs::read_to_string(get_config_path()).unwrap()).unwrap();
        assert_eq!(rewritten.transcription.model_id, None);
        assert!(rewritten.transcription.live_words);
    }

    #[serial_test::serial]
    #[test]
    fn a_patch_selecting_the_streaming_model_turns_live_words_on() {
        let _guard = CONFIG_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _dir = with_temp_data_dir();
        *get_config_instance().write() = Config::default();

        let out = patch_config(serde_json::json!({ "transcription": { "modelId": STREAMING_ID } }))
            .unwrap();
        assert_eq!(out.transcription.model_id, None);
        assert!(out.transcription.live_words);
        assert_eq!(get_config().unwrap().transcription.model_id, None);
        let saved: Config =
            serde_json::from_str(&fs::read_to_string(get_config_path()).unwrap()).unwrap();
        assert_eq!(saved.transcription.model_id, None);
        assert!(saved.transcription.live_words);
    }

    #[serial_test::serial]
    #[test]
    fn a_patch_reports_an_integrations_change_and_rejects_a_bad_value() {
        let _guard = CONFIG_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _dir = with_temp_data_dir();
        *get_config_instance().write() = Config::default();

        let before = get_config().unwrap().integrations;
        let after = patch_config(serde_json::json!({ "integrations": { "apiPort": 9200 } }))
            .unwrap()
            .integrations;
        assert_ne!(before, after);
        assert_eq!(after.api_port, 9200);

        let err = patch_config(serde_json::json!({ "integrations": { "api_port": "x" } }));
        assert!(matches!(err, Err(Error::InvalidPatch(_))));
        assert_eq!(get_config().unwrap().integrations.api_port, 9200);
    }

    #[test]
    fn test_camel_to_snake_no_leading_underscore_on_uppercase_start() {
        // An input that starts with uppercase must not produce a leading underscore.
        assert_eq!(camel_to_snake("URL"), "u_r_l");
        assert_eq!(&camel_to_snake("URL")[..1], "u");
        // No current config field starts uppercase, but the guard must hold.
        assert!(
            !camel_to_snake("Foo").starts_with('_'),
            "leading underscore must be stripped"
        );
    }

    fn non_default_config() -> Config {
        Config {
            version: CURRENT_VERSION,
            audio: AudioConfig {
                fade_while_recording: true,
                device_id: Some("mic-7".into()),
                sample_rate: 48000,
                play_sounds: false,
                sound_volume: 0.25,
                warm_stream: false,
            },
            transcription: TranscriptionConfig {
                model_id: Some("ggml-small".into()),
                live_words: true,
                auto_copy: true,
                auto_paste: false,
                auto_submit: AutoSubmit::CmdEnter,
                normalise_whitespace: false,
                cleanup_punctuation: false,
                sentence_case: true,
                voice_formatting_commands: false,
                dictation_cleanup: false,
                vocabulary_bias: false,
                typing_tool: TypingTool::Dotool,
                model_idle_unload_secs: Some(120),
            },
            shortcuts: ShortcutConfig {
                cancel_recording: None,
                toggle_recording: "F9".into(),
                toggle_recording_alt: Some("F10".into()),
                copy_last: Some("F11".into()),
                toggle_enhancement: Some("F12".into()),
                open_history: Some("F9".into()),
                recording_mode: RecordingMode::TapOrHold,
                hands_free_silence_secs: 4.5,
            },
            enhancement: EnhancementConfig {
                enabled: true,
                model: "qwen".into(),
                prompt_id: "custom".into(),
                ollama_url: "http://ollama:1".into(),
                backend: "openai_compat".into(),
                openai_compat_url: "http://compat:2".into(),
                api_key: Some("k".into()),
            },
            general: GeneralConfig {
                history_max_age_minutes: 60,
                show_in_dock: true,
                check_for_updates: false,
                show_recording_indicator: false,
                indicator_style: IndicatorStyle::Pill,
                window_decorations: false,
                appearance: Appearance::System,
                ui_scale: 100,
                last_run_version: Some("1.2.3".into()),
                whats_new_seen_version: Some("1.2.2".into()),
            },
            recorder: RecorderConfig {
                position: RecorderPosition::BottomLeft,
            },
            integrations: IntegrationsConfig {
                cli_control: true,
                api_enabled: false,
                api_port: 9999,
                mcp_enabled: false,
            },
            telemetry: TelemetryConfig {
                endpoint: "https://otlp.test".into(),
                headers_helper: "helper".into(),
            },
            publish: PublishConfig {
                enabled: true,
                url: "https://dav.test/list".into(),
                username: "u".into(),
            },
            external_dictionary: ExternalDictionaryConfig {
                enabled: true,
                url: "https://wh.test".into(),
                username: "dev".into(),
                device: "box".into(),
                credential_helper: "print-pw".into(),
            },
            meetings: MeetingsConfig { enabled: true },
        }
    }

    #[test]
    fn camelising_a_full_non_default_config_then_canonicalising_restores_it() {
        let cfg = non_default_config();
        let original = serde_json::to_value(&cfg).unwrap();
        let wire = camelise_keys(original.clone());
        assert!(wire["externalDictionary"]["credentialHelper"].is_string());
        assert!(wire["audio"]["deviceId"].is_string());
        assert_eq!(canonicalise_patch_keys(wire), original);
        let back: Config = serde_json::from_value(original.clone()).unwrap();
        assert_eq!(serde_json::to_value(&back).unwrap(), original);
    }

    #[test]
    fn enum_values_keep_their_spelling_when_keys_are_camelised() {
        let wire = camelise_keys(serde_json::to_value(non_default_config()).unwrap());
        assert_eq!(wire["shortcuts"]["recordingMode"], "tap_or_hold");
        assert_eq!(wire["transcription"]["autoSubmit"], "cmd_enter");
    }

    /// The keys the webview receives are the names its `Config` type uses. The
    /// four fields below are on the wire but not modelled in the TypeScript
    /// type; nothing in the webview reads them.
    #[test]
    fn camelised_default_keys_match_the_typescript_config_type() {
        const UNMODELLED: [&str; 4] = [
            "warmStream",
            "modelId",
            "lastRunVersion",
            "whatsNewSeenVersion",
        ];
        let ts_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../src/lib/stores/config.svelte.ts");
        let source = std::fs::read_to_string(&ts_path).unwrap();
        let wire = camelise_keys(serde_json::to_value(Config::default()).unwrap());
        let mut missing = Vec::new();
        for (section, value) in wire.as_object().unwrap() {
            let fields: Vec<&String> = match value.as_object() {
                Some(o) => o.keys().collect(),
                None => vec![],
            };
            for key in std::iter::once(section).chain(fields) {
                if UNMODELLED.contains(&key.as_str()) {
                    continue;
                }
                if !source.contains(&format!("{key}: ")) && !source.contains(&format!("{key}?: ")) {
                    missing.push(key.clone());
                }
            }
        }
        assert!(missing.is_empty(), "not in the TS Config type: {missing:?}");
    }

    #[serial_test::serial]
    #[test]
    fn a_config_file_newer_than_this_build_is_never_written() {
        let _guard = CONFIG_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _dir = with_temp_data_dir();
        let path = get_config_path();
        let newer = format!(
            r#"{{"version": {}, "audio": {{"deviceId": "from-a-newer-build"}}}}"#,
            CURRENT_VERSION + 1
        );
        fs::write(&path, &newer).unwrap();

        let loaded = load_from_disk().expect("a newer file still loads");
        assert_eq!(loaded.version, CURRENT_VERSION + 1);
        *get_config_instance().write() = loaded;

        let err = patch_config(serde_json::json!({ "audio": { "play_sounds": false } }))
            .expect_err("a patch must not overwrite a newer file");
        assert!(err.to_string().contains(&(CURRENT_VERSION + 1).to_string()));
        assert!(save_to_disk(&Config::default()).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), newer);
    }
}
