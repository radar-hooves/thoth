//! Fade the computer's sound out while dictating, and back afterwards.
//!
//! One thread watches the recorder, so every way a recording ends restores the
//! volume. The level to restore is also kept on disk, for a quit or a crash.

use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use parking_lot::Mutex;

static WATCHING: AtomicBool = AtomicBool::new(false);
/// Held while the volume or the saved level changes.
static VOLUME: Mutex<()> = Mutex::new(());

const STEPS: u8 = 5;
const STEP: Duration = Duration::from_millis(40);
/// Lets the start sound finish first.
const CUE: Duration = Duration::from_millis(350);

fn saved_path() -> std::path::PathBuf {
    crate::config::data_dir().join("faded-volume")
}

fn run(program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(program).args(args).output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The output volume from 0 to 1 and whether it is muted; `None` when unreadable.
#[cfg(target_os = "linux")]
fn volume() -> Option<(f32, bool)> {
    parse_wpctl(&run("wpctl", &["get-volume", "@DEFAULT_AUDIO_SINK@"])?)
}

#[cfg(target_os = "linux")]
fn set_volume(level: f32) {
    run(
        "wpctl",
        &["set-volume", "@DEFAULT_AUDIO_SINK@", &format!("{level:.3}")],
    );
}

/// `Volume: 0.45`, with `[MUTED]` appended when muted.
#[cfg(any(target_os = "linux", test))]
fn parse_wpctl(line: &str) -> Option<(f32, bool)> {
    let level = line.strip_prefix("Volume:")?.split_whitespace().next()?;
    Some((level.parse().ok()?, line.contains("[MUTED]")))
}

#[cfg(target_os = "macos")]
fn volume() -> Option<(f32, bool)> {
    let script = |s: &str| run("osascript", &["-e", s]);
    let muted = script("output muted of (get volume settings)")?.trim() != "false";
    let percent: f32 = script("output volume of (get volume settings)")?
        .trim()
        .parse()
        .ok()?;
    Some((percent / 100.0, muted))
}

#[cfg(target_os = "macos")]
fn set_volume(level: f32) {
    let percent = (level * 100.0).round();
    run(
        "osascript",
        &["-e", &format!("set volume output volume {percent}")],
    );
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn volume() -> Option<(f32, bool)> {
    None
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn set_volume(_level: f32) {}

/// Call once a dictation has started. Returns at once.
pub fn start() {
    let enabled = crate::config::get_config().is_ok_and(|c| c.audio.fade_while_recording);
    // A meeting is recording that sound.
    if !enabled || crate::meeting::is_active() || WATCHING.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(|| {
        std::thread::sleep(CUE);
        if crate::audio::is_recording() {
            fade_out();
            while crate::audio::is_recording() {
                std::thread::sleep(Duration::from_millis(100));
            }
            restore();
        }
        WATCHING.store(false, Ordering::SeqCst);
        // A recording that began while this one was winding down.
        if crate::audio::is_recording() {
            start();
        }
    });
}

fn fade_out() {
    let _guard = VOLUME.lock();
    // Muted or silent already: nothing to fade, and nothing to "restore".
    let Some((level, false)) = volume().filter(|(v, _)| *v > 0.0) else {
        return;
    };
    if let Err(e) = std::fs::write(saved_path(), level.to_string()) {
        tracing::warn!("Not fading: could not save the volume: {e}");
        return;
    }
    for step in (0..STEPS).rev() {
        set_volume(level * f32::from(step) / f32::from(STEPS));
        std::thread::sleep(STEP);
    }
}

/// Put the volume back if it is still faded. Also run at startup and on quit.
///
/// shortcut: restores the default output, so a device unplugged mid-dictation
/// keeps the faded level; remember the device if that bites.
pub fn restore() {
    let _guard = VOLUME.lock();
    let Ok(saved) = std::fs::read_to_string(saved_path()) else {
        return;
    };
    if let Ok(level) = saved.parse::<f32>() {
        // Unreadable: keep the saved level, so the next stop or startup retries.
        let Some((now, muted)) = volume() else {
            tracing::warn!("Could not read the volume; it will be restored later");
            return;
        };
        // Raised by hand since: leave it as the user set it.
        if now < level {
            if muted {
                // Nothing to hear, so no ramp. Setting the level does not unmute.
                set_volume(level);
            } else {
                for step in 1..=STEPS {
                    set_volume(now + (level - now) * f32::from(step) / f32::from(STEPS));
                    std::thread::sleep(STEP);
                }
            }
        }
    }
    let _ = std::fs::remove_file(saved_path());
}

#[cfg(test)]
mod tests {
    use super::parse_wpctl;

    #[test]
    fn mute_is_told_apart_from_an_unreadable_volume() {
        assert_eq!(parse_wpctl("Volume: 0.45\n"), Some((0.45, false)));
        assert_eq!(parse_wpctl("Volume: 0.45 [MUTED]\n"), Some((0.45, true)));
        assert_eq!(parse_wpctl("no sink\n"), None);
    }
}
