//! A damaged dictionary file must send nothing to the shared word list.
//!
//! The lists and the config are process-global, so this binary holds one test
//! over one throwaway data directory, set before anything is touched.

use thoth_lib::config::Config;
use thoth_lib::dictionary::{DictionaryEntry, add_dictionary_entry};
use thoth_lib::external_dictionary::sync_external_dictionary_now;

const ROWS: &str = r#"[{"from":"teh","to":"the","caseSensitive":false},{"from":"recieve","to":"receive","caseSensitive":false}]"#;
const TERMS: &str = r#"[{"term":"LiteLLM","aliases":["lite llm"],"policy":"aliasOnly","maxWords":3,"threshold":null}]"#;

#[tokio::test]
async fn a_truncated_dictionary_sends_nothing_until_repaired() {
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
    let write = |name: &str, body: &str| std::fs::write(dir.path().join(name), body).unwrap();
    write("config.json", &serde_json::to_string(&config).unwrap());

    let document = format!(r#"{{"version":1,"entries":{ROWS},"canonicalTerms":{TERMS}}}"#);
    let truncated = r#"{"entries":[{"from":"teh","to":"the","caseSensitive":false},{"from":"rec"#;
    write("dictionary.json", truncated);
    write("canonical_terms.json", &format!(r#"{{"terms":{TERMS}}}"#));
    write("external_dictionary_last_good.json", &document);
    let dictionary = || std::fs::read_to_string(dir.path().join("dictionary.json")).unwrap();

    let post = server
        .mock("POST", "/api/dictionary/changes")
        .expect(0)
        .create_async()
        .await;
    let get = server
        .mock("GET", "/api/dictionary/word-list")
        .with_status(200)
        .with_body(&document)
        .expect(0)
        .create_async()
        .await;

    let status = sync_external_dictionary_now().await.unwrap();
    post.assert_async().await;
    get.assert_async().await;
    let error = status.last_error.expect("the fault is reported");
    assert!(error.contains("dictionary.json"), "{error}");
    assert_eq!(dictionary(), truncated);

    let refused = add_dictionary_entry(DictionaryEntry {
        from: "adn".into(),
        to: "and".into(),
        case_sensitive: false,
    });
    assert!(refused.is_err());
    assert_eq!(dictionary(), truncated);

    server.reset();
    let post = server
        .mock("POST", "/api/dictionary/changes")
        .expect(0)
        .create_async()
        .await;
    let get = server
        .mock("GET", "/api/dictionary/word-list")
        .with_status(200)
        .with_body(&document)
        .create_async()
        .await;
    write("dictionary.json", &format!(r#"{{"entries":{ROWS}}}"#));

    let status = sync_external_dictionary_now().await.unwrap();
    assert_eq!(status.last_error, None);
    post.assert_async().await;
    get.assert_async().await;
}
