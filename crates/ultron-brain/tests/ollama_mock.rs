//! OllamaProvider and Planner against a mock Ollama server.

use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use ultron_brain::{BrainError, Image, LlmProvider, Message, OllamaProvider, PlanContext, Planner};
use ultron_core::config::LlmConfig;
use ultron_core::Command;
use wiremock::matchers::{body_partial_json, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn cfg(url: &str) -> LlmConfig {
    LlmConfig { base_url: url.to_owned(), timeout_secs: 2, ..LlmConfig::default() }
}

fn reply(content: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({
        "model": "gemma4:12b",
        "created_at": "2026-12-15T00:00:00Z",
        "message": { "role": "assistant", "content": content },
        "done": true
    }))
}

fn ctx() -> PlanContext {
    PlanContext {
        window_title: "Untitled - Notepad".into(),
        process_name: Some("notepad.exe".into()),
        tree_text: "e0 window \"Untitled - Notepad\"\n  e1 edit \"Text Editor\"\n".into(),
        element_ids: vec!["e0".into(), "e1".into()],
        screenshot: None,
    }
}

async fn planner_for(server: &MockServer) -> Planner {
    let provider = OllamaProvider::planner(&cfg(&server.uri())).expect("client");
    Planner::new(Arc::new(provider))
}

async fn bodies(server: &MockServer) -> Vec<Value> {
    server
        .received_requests()
        .await
        .unwrap_or_default()
        .iter()
        .map(|r| serde_json::from_slice(&r.body).expect("json body"))
        .collect()
}

#[tokio::test]
async fn valid_plan() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/chat"))
        .and(body_partial_json(json!({"model": "gemma4:12b", "stream": false, "format": "json"})))
        .respond_with(reply(r#"{"steps":[{"cmd":"type","target":"e1","text":"hello"},{"cmd":"done"}]}"#))
        .expect(1)
        .mount(&server)
        .await;

    let plan = planner_for(&server).await.next_plan("type hello", &ctx(), &[]).await.expect("plan");
    assert_eq!(plan.steps[0], Command::Type { target: Some("e1".into()), text: "hello".into() });
    assert!(plan.is_done());

    let body = &bodies(&server).await[0];
    assert_eq!(body["keep_alive"], -1);
    assert_eq!(body["options"]["num_ctx"], 16384);
    assert_eq!(body["messages"][0]["role"], "system");
    let user = body["messages"][1]["content"].as_str().expect("content");
    assert!(user.contains("type hello"));
    assert!(user.contains("e1 edit \"Text Editor\""));
}

#[tokio::test]
async fn plan_in_code_fences() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/chat"))
        .respond_with(reply("Here you go:\n```json\n{\"steps\":[{\"cmd\":\"press\",\"keys\":\"ctrl+s\"}]}\n```"))
        .mount(&server)
        .await;
    let plan = planner_for(&server).await.next_plan("save", &ctx(), &[]).await.expect("plan");
    assert_eq!(plan.steps, vec![Command::Press { keys: "ctrl+s".into() }]);
}

#[tokio::test]
async fn malformed_then_valid_on_retry() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/chat"))
        .respond_with(reply(r#"{"steps":[{"cmd":"format_disk"}]}"#))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/chat"))
        .respond_with(reply(r#"{"steps":[{"cmd":"done"}]}"#))
        .mount(&server)
        .await;

    let plan = planner_for(&server).await.next_plan("x", &ctx(), &[]).await.expect("plan");
    assert_eq!(plan.steps, vec![Command::Done]);

    let bodies = bodies(&server).await;
    assert_eq!(bodies.len(), 2);
    let msgs = bodies[1]["messages"].as_array().expect("messages");
    assert_eq!(msgs.len(), 4, "retry carries the bad reply and the error");
    assert_eq!(msgs[2]["role"], "assistant");
    assert!(msgs[3]["content"].as_str().unwrap_or_default().contains("format_disk"));
}

#[tokio::test]
async fn always_malformed_is_an_error() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/chat"))
        .respond_with(reply("I am not sure what you mean."))
        .expect(3)
        .mount(&server)
        .await;
    let err = planner_for(&server).await.next_plan("x", &ctx(), &[]).await;
    match err {
        Err(BrainError::InvalidPlan { attempts, raw, .. }) => {
            assert_eq!(attempts, 3);
            assert!(raw.contains("not sure"));
        }
        other => panic!("expected InvalidPlan, got {other:?}"),
    }
}

#[tokio::test]
async fn model_not_found_404() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/chat"))
        .respond_with(
            ResponseTemplate::new(404)
                .set_body_json(json!({"error": "model \"gemma4:12b\" not found, try pulling it first"})),
        )
        .mount(&server)
        .await;
    let err = planner_for(&server).await.next_plan("x", &ctx(), &[]).await;
    match err {
        Err(e @ BrainError::ModelNotFound { .. }) => assert!(e.to_string().contains("ollama pull gemma4:12b")),
        other => panic!("expected ModelNotFound, got {other:?}"),
    }
}

#[tokio::test]
async fn model_not_found_in_error_body() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/chat"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({"error": "model 'nope' not found"})))
        .mount(&server)
        .await;
    let p = OllamaProvider::new(&cfg(&server.uri()), "nope").expect("client");
    let err = p.chat(&[Message::user("hi")], &[], true).await;
    assert!(matches!(err, Err(BrainError::ModelNotFound { ref model, .. }) if model == "nope"), "{err:?}");
}

#[tokio::test]
async fn server_error_body() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/chat"))
        .respond_with(ResponseTemplate::new(500).set_body_json(json!({"error": "out of memory"})))
        .mount(&server)
        .await;
    let p = OllamaProvider::planner(&cfg(&server.uri())).expect("client");
    let err = p.chat(&[Message::user("hi")], &[], true).await;
    assert!(
        matches!(err, Err(BrainError::Server { status: 500, ref message }) if message == "out of memory"),
        "{err:?}"
    );
}

#[tokio::test]
async fn timeout() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/chat"))
        .respond_with(reply(r#"[{"cmd":"done"}]"#).set_delay(Duration::from_secs(5)))
        .mount(&server)
        .await;
    let provider = OllamaProvider::planner(&LlmConfig { timeout_secs: 1, ..cfg(&server.uri()) }).expect("client");
    let started = std::time::Instant::now();
    let err = Planner::new(Arc::new(provider)).next_plan("x", &ctx(), &[]).await;
    assert!(matches!(err, Err(BrainError::Timeout { secs: 1 })), "{err:?}");
    assert!(started.elapsed() < Duration::from_secs(4));
}

#[tokio::test]
async fn connection_refused() {
    // Bind a port, then free it, so nothing is listening there.
    let port = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        l.local_addr().expect("addr").port()
    };
    // Windows retries a refused SYN for about 2 s, so allow more than that.
    let c = LlmConfig { timeout_secs: 10, ..cfg(&format!("http://127.0.0.1:{port}")) };
    let p = OllamaProvider::planner(&c).expect("client");
    let err = p.chat(&[Message::user("hi")], &[], true).await;
    match err {
        Err(e @ BrainError::Connection { .. }) => assert!(e.to_string().contains("Ollama running")),
        other => panic!("expected Connection, got {other:?}"),
    }
}

#[tokio::test]
async fn images_are_sent_as_base64() {
    let server = MockServer::start().await;
    Mock::given(method("POST")).and(path("/api/chat")).respond_with(reply("ok")).mount(&server).await;
    let p = OllamaProvider::planner(&cfg(&server.uri())).expect("client");
    let text = p
        .chat(&[Message::system("s"), Message::user("look")], &[Image::new(b"\x89PNG".to_vec())], false)
        .await
        .expect("chat");
    assert_eq!(text, "ok");
    let body = &bodies(&server).await[0];
    assert_eq!(body["messages"][1]["images"][0], "iVBORw==");
    assert!(body.get("format").is_none());
}

#[tokio::test]
async fn missing_message_is_bad_response() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/chat"))
        .respond_with(ResponseTemplate::new(200).set_body_string("not json"))
        .mount(&server)
        .await;
    let p = OllamaProvider::planner(&cfg(&server.uri())).expect("client");
    assert!(matches!(p.chat(&[Message::user("hi")], &[], true).await, Err(BrainError::BadResponse(_))));
}

/// Live test against a real Ollama. Run by hand:
/// `ULTRON_TEST_MODEL=gemma4:12b cargo test -p ultron-brain -- --ignored live_ollama`
#[tokio::test]
#[ignore = "needs a running Ollama with the model pulled"]
async fn live_ollama_plans_typing_into_notepad() {
    let model = std::env::var("ULTRON_TEST_MODEL").unwrap_or_else(|_| "gemma4:12b".into());
    let cfg = LlmConfig { timeout_secs: 180, ..LlmConfig::default() };
    let provider = OllamaProvider::new(&cfg, &model).expect("client");
    let planner = Planner::new(Arc::new(provider));
    let plan = planner.next_plan("type hello into the document", &ctx(), &[]).await.expect("plan");
    println!("{plan:?}");
    assert!(plan.steps.iter().any(|c| matches!(c, Command::Type { .. })));
}
