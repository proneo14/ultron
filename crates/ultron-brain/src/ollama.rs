//! Ollama `/api/chat` client.

use std::time::Duration;

use async_trait::async_trait;
use base64::Engine as _;
use serde::Deserialize;
use serde_json::{json, Value};
use ultron_core::config::LlmConfig;

use crate::error::BrainError;
use crate::provider::{Image, LlmProvider, Message, Role};

/// Talks to a local (or remote) Ollama server.
#[derive(Debug, Clone)]
pub struct OllamaProvider {
    client: reqwest::Client,
    base_url: String,
    model: String,
    keep_alive: Value,
    num_ctx: u32,
    temperature: f32,
    timeout: Duration,
}

impl OllamaProvider {
    /// A client for `model` using the server and options in `cfg`.
    pub fn new(cfg: &LlmConfig, model: &str) -> Result<Self, BrainError> {
        let timeout = Duration::from_secs(cfg.timeout_secs.max(1));
        let client = reqwest::Client::builder()
            .timeout(timeout)
            .connect_timeout(Duration::from_secs(5).min(timeout))
            .build()
            .map_err(|e| BrainError::BadResponse(format!("building HTTP client: {e}")))?;
        Ok(Self {
            client,
            base_url: cfg.base_url.trim_end_matches('/').to_owned(),
            model: model.to_owned(),
            keep_alive: keep_alive_value(&cfg.keep_alive),
            num_ctx: cfg.num_ctx,
            temperature: cfg.temperature,
            timeout,
        })
    }

    /// The planner model from `cfg`.
    pub fn planner(cfg: &LlmConfig) -> Result<Self, BrainError> {
        Self::new(cfg, &cfg.planner_model)
    }

    /// The decider model from `cfg`.
    pub fn decider(cfg: &LlmConfig) -> Result<Self, BrainError> {
        Self::new(cfg, &cfg.decider_model)
    }

    pub fn model(&self) -> &str {
        &self.model
    }

    /// The JSON body sent to `/api/chat`.
    pub fn request_body(&self, messages: &[Message], images: &[Image], json: bool) -> Value {
        let last_user = messages.iter().rposition(|m| m.role == Role::User);
        let encoded: Vec<String> =
            images.iter().map(|i| base64::engine::general_purpose::STANDARD.encode(&i.bytes)).collect();
        let msgs: Vec<Value> = messages
            .iter()
            .enumerate()
            .map(|(i, m)| {
                let mut v = json!({ "role": m.role, "content": m.content });
                if Some(i) == last_user && !encoded.is_empty() {
                    v["images"] = json!(encoded);
                }
                v
            })
            .collect();
        let mut body = json!({
            "model": self.model,
            "messages": msgs,
            "stream": false,
            "keep_alive": self.keep_alive,
            "options": { "num_ctx": self.num_ctx, "temperature": self.temperature },
        });
        if json {
            body["format"] = json!("json");
        }
        body
    }

    fn map_send_error(&self, url: &str, e: reqwest::Error) -> BrainError {
        // A refused or timed-out connect is a reachability problem, not a slow model.
        if e.is_connect() {
            BrainError::Connection { url: url.to_owned(), message: root_cause(&e) }
        } else if e.is_timeout() {
            BrainError::Timeout { secs: self.timeout.as_secs() }
        } else {
            BrainError::BadResponse(root_cause(&e))
        }
    }
}

/// Ollama wants keep_alive as a number of seconds (`-1` = forever) or a
/// duration string like `5m`; a bare `"-1"` string is rejected, so send numbers as numbers.
fn keep_alive_value(s: &str) -> Value {
    let s = s.trim();
    if let Ok(n) = s.parse::<i64>() {
        json!(n)
    } else if let Ok(f) = s.parse::<f64>() {
        json!(f)
    } else {
        json!(s)
    }
}

fn root_cause(e: &(dyn std::error::Error + 'static)) -> String {
    let mut msg = e.to_string();
    let mut src = e.source();
    while let Some(s) = src {
        msg = format!("{msg}: {s}");
        src = s.source();
    }
    msg
}

#[derive(Deserialize)]
struct ChatResponse {
    message: Option<ResponseMessage>,
    error: Option<String>,
}

#[derive(Deserialize)]
struct ResponseMessage {
    content: String,
}

#[async_trait]
impl LlmProvider for OllamaProvider {
    fn name(&self) -> String {
        format!("ollama:{}", self.model)
    }

    async fn chat(&self, messages: &[Message], images: &[Image], json: bool) -> Result<String, BrainError> {
        let url = format!("{}/api/chat", self.base_url);
        let body = self.request_body(messages, images, json);
        tracing::debug!(model = %self.model, messages = messages.len(), images = images.len(), "ollama chat");

        let resp = self.client.post(&url).json(&body).send().await.map_err(|e| self.map_send_error(&url, e))?;
        let status = resp.status();
        let text = resp.text().await.map_err(|e| self.map_send_error(&url, e))?;
        let parsed: Option<ChatResponse> = serde_json::from_str(&text).ok();
        let error = parsed.as_ref().and_then(|p| p.error.clone());

        if let Some(message) = error.clone().filter(|m| is_model_missing(m)) {
            return Err(BrainError::ModelNotFound { model: self.model.clone(), message });
        }
        if status == reqwest::StatusCode::NOT_FOUND {
            let message = error.unwrap_or_else(|| snippet(&text));
            return Err(BrainError::ModelNotFound { model: self.model.clone(), message });
        }
        if !status.is_success() || error.is_some() {
            let message = error.unwrap_or_else(|| snippet(&text));
            return Err(BrainError::Server { status: status.as_u16(), message });
        }
        match parsed.and_then(|p| p.message) {
            Some(m) => Ok(m.content),
            None => Err(BrainError::BadResponse(format!("no message in reply: {}", snippet(&text)))),
        }
    }
}

fn is_model_missing(message: &str) -> bool {
    let m = message.to_ascii_lowercase();
    m.contains("not found") && m.contains("model")
}

fn snippet(text: &str) -> String {
    let t: String = text.chars().take(300).collect();
    if t.is_empty() {
        "(empty body)".into()
    } else {
        t
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn provider() -> OllamaProvider {
        OllamaProvider::planner(&LlmConfig::default()).expect("client")
    }

    #[test]
    fn body_has_ollama_fields() {
        let p = provider();
        let body = p.request_body(&[Message::system("s"), Message::user("u")], &[], true);
        assert_eq!(body["model"], "gemma4:12b");
        assert_eq!(body["stream"], false);
        assert_eq!(body["format"], "json");
        assert_eq!(body["keep_alive"], -1);
        assert_eq!(body["options"]["num_ctx"], 16384);
        assert_eq!(body["options"]["temperature"], 0.0);
        assert_eq!(body["messages"][0]["role"], "system");
        assert_eq!(body["messages"][1]["content"], "u");
        assert!(body["messages"][1].get("images").is_none());
    }

    #[test]
    fn no_format_without_json() {
        let body = provider().request_body(&[Message::user("u")], &[], false);
        assert!(body.get("format").is_none());
    }

    #[test]
    fn images_go_on_last_user_message_as_base64() {
        let msgs = [Message::user("first"), Message::assistant("a"), Message::user("second")];
        let body = provider().request_body(&msgs, &[Image::new(b"abc".to_vec())], true);
        assert!(body["messages"][0].get("images").is_none());
        assert_eq!(body["messages"][2]["images"][0], "YWJj");
    }

    #[test]
    fn keep_alive_forms() {
        assert_eq!(keep_alive_value("-1"), json!(-1));
        assert_eq!(keep_alive_value("300"), json!(300));
        assert_eq!(keep_alive_value("5m"), json!("5m"));
    }

    #[test]
    fn model_missing_detection() {
        assert!(is_model_missing("model 'x' not found, try pulling it first"));
        assert!(!is_model_missing("out of memory"));
    }
}
