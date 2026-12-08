use crate::config::AutoSubmit;
use enigo::{Direction, Enigo, Key, Keyboard, Settings};
use std::{thread, time::Duration};

pub(super) fn type_text(text: &str, delay_ms: u64) -> Result<(), String> {
    let mut enigo = Enigo::new(&Settings::default()).map_err(|e| e.to_string())?;
    if delay_ms == 0 {
        return enigo.text(text).map_err(|e| e.to_string());
    }
    for character in text.chars() {
        enigo
            .text(&character.to_string())
            .map_err(|e| e.to_string())?;
        thread::sleep(Duration::from_millis(delay_ms));
    }
    Ok(())
}

pub(super) fn paste() -> Result<(), String> {
    press(Key::V, true)
}

pub(super) fn submit(combo: AutoSubmit) -> Result<(), String> {
    press(
        Key::Return,
        matches!(combo, AutoSubmit::CtrlEnter | AutoSubmit::CmdEnter),
    )
}

fn press(key: Key, with_control: bool) -> Result<(), String> {
    let mut enigo = Enigo::new(&Settings::default()).map_err(|e| e.to_string())?;
    if with_control {
        enigo
            .key(Key::Control, Direction::Press)
            .map_err(|e| e.to_string())?;
    }
    let click = enigo.key(key, Direction::Click);
    if with_control {
        let release = enigo.key(Key::Control, Direction::Release);
        click.and(release).map_err(|e| e.to_string())
    } else {
        click.map_err(|e| e.to_string())
    }
}
