//! Changes made while the external dictionary is off are never sent.
//!
//! The lists and the config are process-global, so this binary holds one test
//! over one throwaway data directory, set before anything is touched.

use serde_json::{Value, json};
use thoth_lib::config::{Config, patch_config};
use thoth_lib::dictionary::{
    DictionaryEntry, add_dictionary_entry, get_dictionary_entries, remove_dictionary_entry,
    remove_dictionary_entry_by_from, update_dictionary_entry,
};
use thoth_lib::external_dictionary::sync_external_dictionary_now;

const PATH: &str = "/api/dictionary/word-list";
const CHANGES: &str = "/api/dictionary/changes";

fn row(from: &str, to: &str) -> DictionaryEntry {
    DictionaryEntry {
        from: from.into(),
        to: to.into(),
        case_sensitive: false,
    }
}

fn document(entries: &[DictionaryEntry]) -> String {
    json!({
        "version": 1,
        "entries": entries,
        "canonicalTerms": [{"term": "LiteLLM", "aliases": ["lite llm"]}],
    })
    .to_string()
}

fn set_enabled(enabled: bool) {
    patch_config(json!({"external_dictionary": {"enabled": enabled}})).unwrap();
}

async fn sync() -> Option<String> {
    sync_external_dictionary_now().await.unwrap().last_error
}

async fn serve(server: &mut mockito::ServerGuard, rows: &[DictionaryEntry]) -> mockito::Mock {
    server
        .mock("GET", PATH)
        .with_status(200)
        .with_body(document(rows))
        .create_async()
        .await
}

#[tokio::test]
async fn edits_made_while_off_are_never_sent() {
    let dir = tempfile::tempdir().unwrap();
    // SAFETY: the only test in this binary, and nothing has read the variable yet.
    unsafe { std::env::set_var("THOTH_DATA_DIR", dir.path()) };
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();

    let mut server = mockito::Server::new_async().await;
    let mut config = Config::default();
    config.audio.play_sounds = false;
    config.external_dictionary.enabled = true;
    config.external_dictionary.url = server.url();
    config.external_dictionary.username = "u".into();
    config.external_dictionary.device = "testdevice".into();
    config.external_dictionary.credential_helper = "echo pw".into();
    std::fs::write(
        dir.path().join("config.json"),
        serde_json::to_string(&config).unwrap(),
    )
    .unwrap();

    let three = [row("teh", "the"), row("adn", "and"), row("hte", "the")];
    let _get = serve(&mut server, &three).await;
    assert_eq!(sync().await, None);
    assert_eq!(get_dictionary_entries().unwrap(), three);

    // An edit or delete of an entry that has changed since it was seen.
    assert!(remove_dictionary_entry(row("adn", "stale")).is_err());
    assert!(update_dictionary_entry(row("adn", "stale"), row("adn", "x")).is_err());
    assert_eq!(get_dictionary_entries().unwrap(), three);

    // Off, edit, on: the service's list is adopted and nothing is sent.
    set_enabled(false);
    remove_dictionary_entry_by_from("adn").unwrap();
    add_dictionary_entry(row("local", "Local")).unwrap();
    let edited = get_dictionary_entries().unwrap();
    set_enabled(true);
    let post = server.mock("POST", CHANGES).expect(0).create_async().await;

    // The local lists cannot be saved aside: they are not replaced.
    let backup = dir.path().join("dictionary_before_external.json");
    std::fs::remove_file(&backup).unwrap();
    std::fs::create_dir(&backup).unwrap();
    assert!(sync().await.is_some());
    assert_eq!(get_dictionary_entries().unwrap(), edited);
    std::fs::remove_dir(&backup).unwrap();

    assert_eq!(sync().await, None);
    post.assert_async().await;
    assert_eq!(get_dictionary_entries().unwrap(), three);
    let before: Value = serde_json::from_str(
        &std::fs::read_to_string(dir.path().join("dictionary_before_external.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(before["entries"], json!(edited));

    // On with the service failing: the removal is sent once it returns.
    server.reset();
    let _post = server
        .mock("POST", CHANGES)
        .with_status(500)
        .create_async()
        .await;
    let _get = server
        .mock("GET", PATH)
        .with_status(500)
        .create_async()
        .await;
    remove_dictionary_entry_by_from("adn").unwrap();
    assert!(sync().await.is_some());
    server.reset();
    let post = server
        .mock("POST", CHANGES)
        .match_body(mockito::Matcher::Json(json!({"changes": [
            {"kind": "entry", "op": "remove", "from": "adn", "to": "and", "caseSensitive": false}
        ]})))
        .expect(1)
        .create_async()
        .await;
    let two = [row("teh", "the"), row("hte", "the")];
    let _get = serve(&mut server, &two).await;
    assert_eq!(sync().await, None);
    post.assert_async().await;
    assert_eq!(get_dictionary_entries().unwrap(), two);

    // Off, edit and on again while a sync is waiting on the service: that sync
    // keeps nothing, so it can neither undo the edit nor leave a base to diff.
    server.reset();
    let body = document(&two);
    let _get = server
        .mock("GET", PATH)
        .with_status(200)
        .with_chunked_body(move |w| {
            set_enabled(false);
            remove_dictionary_entry_by_from("hte").unwrap();
            set_enabled(true);
            w.write_all(body.as_bytes())
        })
        .create_async()
        .await;
    assert_eq!(sync().await, None);
    assert_eq!(get_dictionary_entries().unwrap(), [row("teh", "the")]);
    assert!(
        !dir.path()
            .join("external_dictionary_last_good.json")
            .exists()
    );

    // Off alone while a sync that sent a removal is waiting: the removal must
    // not be sent a second time once it is on again.
    server.reset();
    let _get = serve(&mut server, &two).await;
    assert_eq!(sync().await, None);
    remove_dictionary_entry_by_from("hte").unwrap();
    server.reset();
    let post = server.mock("POST", CHANGES).expect(1).create_async().await;
    let body = document(&two[..1]);
    let _get = server
        .mock("GET", PATH)
        .with_status(200)
        .with_chunked_body(move |w| {
            set_enabled(false);
            w.write_all(body.as_bytes())
        })
        .create_async()
        .await;
    assert_eq!(sync().await, None);
    set_enabled(true);
    let _get = serve(&mut server, &two).await;
    assert_eq!(sync().await, None);
    post.assert_async().await;
    assert_eq!(get_dictionary_entries().unwrap(), two);
}
