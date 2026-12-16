//! The provider trait every LLM backend implements, plus a scripted fake for tests.

use std::collections::VecDeque;
use std::sync::Mutex;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::error::BrainError;

/// Who wrote a chat message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    System,
    User,
    Assistant,
}

/// One chat message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message {
    pub role: Role,
    pub content: String,
}

impl Message {
    pub fn system(content: impl Into<String>) -> Self {
        Self { role: Role::System, content: content.into() }
    }
    pub fn user(content: impl Into<String>) -> Self {
        Self { role: Role::User, content: content.into() }
    }
    pub fn assistant(content: impl Into<String>) -> Self {
        Self { role: Role::Assistant, content: content.into() }
    }
}

/// An encoded image (PNG or JPEG bytes) to show the model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    pub bytes: Vec<u8>,
}

impl Image {
    pub fn new(bytes: Vec<u8>) -> Self {
        Self { bytes }
    }
}

/// A chat-capable LLM backend.
///
/// `images` are attached to the last user message. With `json` set, the
/// provider asks the model for a JSON-only reply when the backend supports it.
#[async_trait]
pub trait LlmProvider: Send + Sync {
    /// Short name for logs, e.g. `ollama:gemma4:12b`.
    fn name(&self) -> String;

    /// Send the conversation and return the model's reply text.
    async fn chat(&self, messages: &[Message], images: &[Image], json: bool) -> Result<String, BrainError>;
}

/// One recorded call to a [`ScriptedProvider`].
#[derive(Debug, Clone, PartialEq)]
pub struct RecordedCall {
    pub messages: Vec<Message>,
    pub image_count: usize,
    pub json: bool,
}

/// A fake provider that replays canned replies in order and records every call.
#[derive(Debug, Default)]
pub struct ScriptedProvider {
    replies: Mutex<VecDeque<Result<String, BrainError>>>,
    calls: Mutex<Vec<RecordedCall>>,
}

impl ScriptedProvider {
    /// A provider that answers with `replies`, one per call.
    pub fn new<I, S>(replies: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self::with_results(replies.into_iter().map(|r| Ok(r.into())))
    }

    /// Like [`ScriptedProvider::new`], but replies may be errors.
    pub fn with_results(replies: impl IntoIterator<Item = Result<String, BrainError>>) -> Self {
        Self { replies: Mutex::new(replies.into_iter().collect()), calls: Mutex::new(Vec::new()) }
    }

    /// Every call made so far.
    pub fn calls(&self) -> Vec<RecordedCall> {
        self.calls.lock().map(|c| c.clone()).unwrap_or_default()
    }
}

#[async_trait]
impl LlmProvider for ScriptedProvider {
    fn name(&self) -> String {
        "scripted".into()
    }

    async fn chat(&self, messages: &[Message], images: &[Image], json: bool) -> Result<String, BrainError> {
        if let Ok(mut calls) = self.calls.lock() {
            calls.push(RecordedCall { messages: messages.to_vec(), image_count: images.len(), json });
        }
        let next = self.replies.lock().ok().and_then(|mut r| r.pop_front());
        next.unwrap_or(Err(BrainError::ScriptExhausted))
    }
}
