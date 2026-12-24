//! The HTTP control API refuses dictionary writes while the external dictionary
//! is on, as the MCP server does.
//!
//! The dictionary and the config are process-global, so this binary holds one
//! test over one throwaway data directory, set before anything is touched.

use serde_json::json;
use thoth_lib::config::Config;

#[tokio::test]
async fn dictionary_writes_are_refused_while_the_external_dictionary_is_on() {
    let dir = tempfile::tempdir().unwrap();
    // SAFETY: the only test in this binary, and nothing has read the variable yet.
    unsafe { std::env::set_var("THOTH_DATA_DIR", dir.path()) };
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();

    let mut config = Config::default();
    config.audio.play_sounds = false;
    config.external_dictionary.enabled = true;
    let write = |name: &str, body: &str| std::fs::write(dir.path().join(name), body).unwrap();
    write("config.json", &serde_json::to_string(&config).unwrap());
    let seeded = r#"{"entries":[{"from":"teh","to":"the","caseSensitive":false}]}"#;
    write("dictionary.json", seeded);
    let dictionary = || std::fs::read_to_string(dir.path().join("dictionary.json")).unwrap();

    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    thoth_lib::control_api::start(port, "token".into(), false)
        .await
        .unwrap();

    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let request = |method: reqwest::Method, path: &str| {
        http.request(method, format!("http://127.0.0.1:{port}{path}"))
            .bearer_auth("token")
    };
    let send = |method, path, body: serde_json::Value| {
        let request = request(method, path)
            .header("content-type", "application/json")
            .body(body.to_string());
        async move { request.send().await.unwrap().status().as_u16() }
    };
    use reqwest::Method;

    let entry = json!({"from":"adn","to":"and","caseSensitive":false});
    let import = json!({"json": r#"{"entries":[]}"#, "merge": false});
    let refused = [
        send(Method::POST, "/dictionary", entry.clone()).await,
        send(Method::PUT, "/dictionary/0", entry.clone()).await,
        send(Method::PUT, "/dictionary/9", entry.clone()).await,
        send(Method::DELETE, "/dictionary/0", json!(null)).await,
        send(Method::DELETE, "/dictionary/9", json!(null)).await,
        send(Method::POST, "/dictionary/import", import).await,
    ];
    assert_eq!(refused, [409; 6]);
    assert_eq!(dictionary(), seeded);
    for path in ["/dictionary", "/dictionary/export"] {
        assert_eq!(send(Method::GET, path, json!(null)).await, 200);
    }

    let off = json!({"external_dictionary": {"enabled": false}});
    assert_eq!(send(Method::PATCH, "/settings", off).await, 200);
    assert_eq!(send(Method::POST, "/dictionary", entry).await, 201);

    thoth_lib::control_api::stop().await;
}
