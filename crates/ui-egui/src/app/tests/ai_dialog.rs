use super::*;
use tomato_core::ai_sql::settings::{Profile, Settings};

#[test]
fn ai_sql_migrates_the_saved_configuration_and_uses_the_selected_global_model() -> anyhow::Result<()>
{
    let directory = tempfile::tempdir()?;
    let config = directory.path().join("global.json");
    let ctx = egui::Context::default();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let listener = runtime.block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))?;
    let base = format!("http://{}/v1", listener.local_addr()?);
    let (sent, received) = std::sync::mpsc::channel();
    let server = runtime.spawn(async move {
        let routes = axum::Router::new().route(
            "/v1/chat/completions",
            axum::routing::post(
                move |headers: axum::http::HeaderMap,
                      axum::Json(body): axum::Json<serde_json::Value>| {
                    let authorized = headers
                        .get(axum::http::header::AUTHORIZATION)
                        .is_some_and(|value| value == "Bearer old-fixture-key");
                    let _ = sent.send((body, authorized));
                    async {
                        axum::Json(
                            serde_json::json!({"choices": [{"message": {"content": "SELECT 1"}}]}),
                        )
                    }
                },
            ),
        );
        axum::serve(listener, routes).await
    });
    std::fs::write(
        &config,
        serde_json::to_vec(&serde_json::json!({
            "aiModel": "old-model", "aiApiBaseUrl": base, "aiApiKey": "old-fixture-key",
            "aiRequestTimeoutSeconds": 12, "aiIncludeSchema": false, "future": {"preserve": 42}
        }))?,
    )?;
    let mut app = TomatoApp::with_repository(
        &ctx,
        runtime,
        ConnectionFileRepository::new(directory.path().join("connections.json")),
    );
    let migrated = Profile::read_all(&app.settings)
        .pop()
        .expect("imported global model");
    assert_eq!(Profile::default_id(&app.settings), migrated.id);
    assert_eq!(migrated.model(), "old-model");
    assert_eq!(migrated.settings().timeout, 12);
    assert!(!migrated.settings().include_schema);
    let bytes = std::fs::read_to_string(&config)?;
    assert!(!bytes.contains("old-fixture-key"));
    let saved: serde_json::Value = serde_json::from_str(&bytes)?;
    assert_eq!(saved["future"]["preserve"], 42);
    assert_eq!(saved["aiModel"], "old-model");
    assert!(
        saved["aiModelProfiles"][0]["aiApiKey"]
            .as_str()
            .unwrap()
            .starts_with("TOMATO_ENCRYPTED:")
    );
    assert!(
        directory
            .path()
            .join("global.json.before-rust.bak")
            .is_file()
    );

    let mut alternative = Settings::read(&app.settings);
    alternative.model = "different-global-default".into();
    let alternative = Profile::new("Other model".into(), &alternative);
    Profile::set_default(&mut app.settings, alternative.id.clone());
    Profile::store_all(&[migrated, alternative], &mut app.settings)?;
    let mut tab = tabs::create_tab(Connection::new("SQLITE"), None)?;
    if let Panel::Sql { workbench, sql, .. } = &mut tab.panel {
        workbench.schema = "main".into();
        *sql = "-- ai: Select one row".into();
    }
    let id = tab.id.clone();
    app.tabs.push(tab);

    app.open_ai_settings(None);
    assert_eq!(app.section, 4);
    assert!(app.settings_page == settings::Page::Models);
    assert!(app.ai_dialog.is_none());

    app.switch_module(0);
    app.request_ai_sql(&id, false);
    let (request, authorized) = received.recv_timeout(std::time::Duration::from_secs(5))?;
    assert!(authorized);
    assert_eq!(request["model"], "different-global-default");
    assert_eq!(std::fs::read_to_string(&config)?, bytes);
    server.abort();
    Ok(())
}
