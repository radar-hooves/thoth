//! The language being dictated. It is chosen, never detected or translated:
//! the one setting decides what Whisper is told and whether the English-only
//! tidying runs.

use serde::Serialize;

use super::manifest::{self, RemoteModelInfo};

pub const ENGLISH: &str = "en";

/// The effective language: the saved choice as far as the active model can
/// honour it. Never written back, so switching models keeps the choice.
pub fn effective(chosen: &str, model_id: Option<&str>) -> String {
    if chosen == ENGLISH || whisper_rs::get_lang_id(chosen).is_none() {
        return ENGLISH.to_string();
    }
    match active_model(model_id) {
        Some(model) if is_english_only(&model) => ENGLISH.to_string(),
        _ => chosen.to_string(),
    }
}

/// [`effective`] for the saved settings.
pub fn dictation_language() -> String {
    crate::config::get_config().map_or_else(
        |_| ENGLISH.to_string(),
        |c| {
            effective(
                &c.transcription.language,
                c.transcription.model_id.as_deref(),
            )
        },
    )
}

fn active_model(configured: Option<&str>) -> Option<RemoteModelInfo> {
    let models = manifest::get_fallback_manifest().models;
    let id = manifest::resolve_selected_id(&models, configured)?.to_string();
    models.into_iter().find(|m| m.id == id)
}

fn is_english_only(model: &RemoteModelInfo) -> bool {
    model.languages == [ENGLISH]
}

#[derive(Debug, Serialize)]
pub struct Language {
    pub code: String,
    pub name: String,
}

/// What the Settings row offers for the active model.
#[derive(Debug, Serialize)]
pub struct LanguageChoice {
    pub options: Vec<Language>,
    /// What choosing does with this model.
    pub hint: String,
}

fn language(code: &str) -> Option<Language> {
    let id = whisper_rs::get_lang_id(code)?;
    let full = whisper_rs::get_lang_str_full(id)?;
    let mut chars = full.chars();
    let name = chars.next()?.to_uppercase().chain(chars).collect();
    Some(Language {
        code: code.to_string(),
        name,
    })
}

fn choice_for(model: Option<&RemoteModelInfo>) -> LanguageChoice {
    let listed: Vec<&str> = model
        .map(|m| m.languages.iter().map(String::as_str).collect())
        .unwrap_or_default();
    // `multilingual` stands for a list the manifest does not spell out.
    let codes: Vec<&str> = if listed.is_empty() || listed.contains(&"multilingual") {
        (0..=whisper_rs::get_lang_max_id())
            .filter_map(whisper_rs::get_lang_str)
            .collect()
    } else {
        listed
    };
    let mut options: Vec<Language> = codes.into_iter().filter_map(language).collect();
    options.sort_by(|a, b| (a.code != ENGLISH, &a.name).cmp(&(b.code != ENGLISH, &b.name)));
    let hint = match model {
        Some(m) if is_english_only(m) => "This model hears English only.",
        Some(m) if m.model_type != "whisper_ggml" => {
            "This model detects the language itself. Another choice turns off English tidying."
        }
        _ => "English tidying and live words are off for other languages.",
    };
    LanguageChoice {
        options,
        hint: hint.to_string(),
    }
}

#[tauri::command]
pub fn dictation_language_choice() -> LanguageChoice {
    let configured = crate::config::get_config()
        .ok()
        .and_then(|c| c.transcription.model_id);
    choice_for(active_model(configured.as_deref()).as_ref())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(id: &str) -> RemoteModelInfo {
        manifest::get_fallback_manifest()
            .models
            .into_iter()
            .find(|m| m.id == id)
            .unwrap()
    }

    #[test]
    fn a_chosen_language_holds_only_where_the_model_can_honour_it() {
        assert_eq!(effective("de", Some("ggml-large-v3-turbo")), "de");
        assert_eq!(effective("de", Some("ggml-small.en")), ENGLISH);
        assert_eq!(effective("xx", Some("ggml-large-v3-turbo")), ENGLISH);
        assert_eq!(effective(ENGLISH, None), ENGLISH);
    }

    #[test]
    fn the_offer_follows_the_model() {
        let codes = |id: &str| {
            choice_for(Some(&model(id)))
                .options
                .into_iter()
                .map(|l| l.code)
                .collect::<Vec<_>>()
        };
        assert_eq!(codes("ggml-small.en"), [ENGLISH]);
        let turbo = codes("ggml-large-v3-turbo");
        assert_eq!(turbo[0], ENGLISH);
        assert!(turbo.contains(&"ja".to_string()));
        let v3 = codes("parakeet-tdt-0.6b-v3-int8");
        assert!(v3.contains(&"de".to_string()) && !v3.contains(&"ja".to_string()));
    }
}
