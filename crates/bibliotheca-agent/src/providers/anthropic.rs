//! Provedor **Anthropic (Claude Messages API)** com tool use e visão (base64 PNG).

use reqwest::Client;
use serde_json::{json, Value};

use super::{
    ChatMessage, LlmProvider, LlmTurnResponse, MessageRole, ProviderError, ProviderResult,
    ToolCall, ToolSpec,
};

pub struct AnthropicProvider {
    client: Client,
    base_url: String,
    model: String,
    api_key: String,
}

impl AnthropicProvider {
    pub fn new(
        client: Client,
        base_url: impl Into<String>,
        model: impl Into<String>,
        api_key: impl Into<String>,
    ) -> Self {
        Self {
            client,
            base_url: base_url.into().trim_end_matches('/').to_string(),
            model: model.into(),
            api_key: api_key.into(),
        }
    }
}

impl LlmProvider for AnthropicProvider {
    fn provider_name(&self) -> &'static str {
        "Anthropic (Claude)"
    }

    async fn complete(
        &self,
        messages: &[ChatMessage],
        tools: &[ToolSpec],
    ) -> ProviderResult<LlmTurnResponse> {
        if self.api_key.trim().is_empty() {
            return Err(ProviderError::MissingKey(self.provider_name().into()));
        }

        let mut system_text = String::new();
        let mut msgs_json = Vec::new();

        for msg in messages {
            match msg.role {
                MessageRole::System => {
                    if !system_text.is_empty() {
                        system_text.push('\n');
                    }
                    system_text.push_str(&msg.content);
                }
                MessageRole::User => {
                    let mut blocks = vec![json!({ "type": "text", "text": msg.content })];
                    for img in &msg.images {
                        blocks.push(json!({
                            "type": "image",
                            "source": {
                                "type": "base64",
                                "media_type": img.mime_type,
                                "data": img.base64_data,
                            }
                        }));
                    }
                    msgs_json.push(json!({ "role": "user", "content": blocks }));
                }
                MessageRole::Assistant => {
                    let mut blocks = Vec::new();
                    if !msg.content.is_empty() {
                        blocks.push(json!({ "type": "text", "text": msg.content }));
                    }
                    for tc in &msg.tool_calls {
                        blocks.push(json!({
                            "type": "tool_use",
                            "id": tc.id,
                            "name": tc.name,
                            "input": tc.arguments,
                        }));
                    }
                    if !blocks.is_empty() {
                        msgs_json.push(json!({ "role": "assistant", "content": blocks }));
                    }
                }
                MessageRole::Tool => {
                    let mut content_blocks = vec![json!({ "type": "text", "text": msg.content })];
                    for img in &msg.images {
                        content_blocks.push(json!({
                            "type": "image",
                            "source": {
                                "type": "base64",
                                "media_type": img.mime_type,
                                "data": img.base64_data,
                            }
                        }));
                    }
                    msgs_json.push(json!({
                        "role": "user",
                        "content": [{
                            "type": "tool_result",
                            "tool_use_id": msg.tool_call_id.clone().unwrap_or_default(),
                            "content": content_blocks,
                        }]
                    }));
                }
            }
        }

        let mut body = json!({
            "model": self.model,
            "max_tokens": 2048,
            "messages": msgs_json,
        });
        if !system_text.is_empty() {
            body["system"] = json!(system_text);
        }
        if !tools.is_empty() {
            let tlist: Vec<Value> = tools
                .iter()
                .map(|t| {
                    json!({
                        "name": t.name,
                        "description": t.description,
                        "input_schema": t.parameters,
                    })
                })
                .collect();
            body["tools"] = json!(tlist);
        }

        let url = format!("{}/v1/messages", self.base_url);
        let resp = self
            .client
            .post(&url)
            .header("x-api-key", self.api_key.trim())
            .header("anthropic-version", "2023-06-01")
            .json(&body)
            .send()
            .await
            .map_err(|source| ProviderError::Http {
                provider: self.provider_name().into(),
                source,
            })?;

        let status = resp.status();
        let text_body = resp.text().await.map_err(|source| ProviderError::Http {
            provider: self.provider_name().into(),
            source,
        })?;
        if !status.is_success() {
            return Err(ProviderError::ApiStatus {
                provider: self.provider_name().into(),
                status: status.as_u16(),
                body: text_body,
            });
        }

        let parsed: Value =
            serde_json::from_str(&text_body).map_err(|e| ProviderError::InvalidResponse {
                provider: self.provider_name().into(),
                message: e.to_string(),
            })?;

        let mut out_text = Vec::new();
        let mut tool_calls = Vec::new();
        if let Some(arr) = parsed.get("content").and_then(Value::as_array) {
            for block in arr {
                match block.get("type").and_then(Value::as_str) {
                    Some("text") => {
                        if let Some(t) = block.get("text").and_then(Value::as_str) {
                            out_text.push(t.to_string());
                        }
                    }
                    Some("tool_use") => {
                        let id = block
                            .get("id")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        let name = block
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        let input = block.get("input").cloned().unwrap_or_else(|| json!({}));
                        if !name.is_empty() {
                            tool_calls.push(ToolCall {
                                id,
                                name,
                                arguments: input,
                            });
                        }
                    }
                    _ => {}
                }
            }
        }

        Ok(LlmTurnResponse {
            text: out_text.join("\n"),
            tool_calls,
        })
    }
}
