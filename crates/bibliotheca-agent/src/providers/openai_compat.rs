//! Provedor **OpenAI-Compatível** (cobre OpenAI, OpenRouter, DeepSeek, Groq, Ollama e LM Studio).

use reqwest::Client;
use serde_json::{json, Value};

use super::{
    ChatMessage, LlmProvider, LlmTurnResponse, MessageRole, ProviderError, ProviderResult,
    ToolCall, ToolSpec,
};

pub struct OpenAiCompatProvider {
    client: Client,
    base_url: String,
    model: String,
    api_key: String,
}

impl OpenAiCompatProvider {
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

    fn is_local(&self) -> bool {
        self.base_url.contains("localhost") || self.base_url.contains("127.0.0.1")
    }
}

impl LlmProvider for OpenAiCompatProvider {
    fn provider_name(&self) -> &'static str {
        "OpenAI-Compatível"
    }

    async fn complete(
        &self,
        messages: &[ChatMessage],
        tools: &[ToolSpec],
    ) -> ProviderResult<LlmTurnResponse> {
        if self.api_key.trim().is_empty() && !self.is_local() {
            return Err(ProviderError::MissingKey(self.provider_name().into()));
        }

        let mut msgs_json = Vec::new();
        for msg in messages {
            match msg.role {
                MessageRole::System => {
                    msgs_json.push(json!({ "role": "system", "content": msg.content }));
                }
                MessageRole::User => {
                    if msg.images.is_empty() {
                        msgs_json.push(json!({ "role": "user", "content": msg.content }));
                    } else {
                        let mut parts = vec![json!({ "type": "text", "text": msg.content })];
                        for img in &msg.images {
                            parts.push(json!({
                                "type": "image_url",
                                "image_url": {
                                    "url": format!("data:{};base64,{}", img.mime_type, img.base64_data)
                                }
                            }));
                        }
                        msgs_json.push(json!({ "role": "user", "content": parts }));
                    }
                }
                MessageRole::Assistant => {
                    let mut obj = json!({
                        "role": "assistant",
                        "content": if msg.content.is_empty() { Value::Null } else { json!(msg.content) }
                    });
                    if !msg.tool_calls.is_empty() {
                        let tcs: Vec<Value> = msg
                            .tool_calls
                            .iter()
                            .map(|tc| {
                                json!({
                                    "id": tc.id,
                                    "type": "function",
                                    "function": {
                                        "name": tc.name,
                                        "arguments": tc.arguments.to_string(),
                                    }
                                })
                            })
                            .collect();
                        obj["tool_calls"] = json!(tcs);
                    }
                    msgs_json.push(obj);
                }
                MessageRole::Tool => {
                    msgs_json.push(json!({
                        "role": "tool",
                        "tool_call_id": msg.tool_call_id.clone().unwrap_or_default(),
                        "content": msg.content,
                    }));
                    if !msg.images.is_empty() {
                        let mut parts = vec![json!({
                            "type": "text",
                            "text": "Imagens das páginas renderizadas para análise visual:"
                        })];
                        for img in &msg.images {
                            parts.push(json!({
                                "type": "image_url",
                                "image_url": {
                                    "url": format!("data:{};base64,{}", img.mime_type, img.base64_data)
                                }
                            }));
                        }
                        msgs_json.push(json!({ "role": "user", "content": parts }));
                    }
                }
            }
        }

        let mut body = json!({
            "model": self.model,
            "messages": msgs_json,
        });
        if !tools.is_empty() {
            let tlist: Vec<Value> = tools
                .iter()
                .map(|t| {
                    json!({
                        "type": "function",
                        "function": {
                            "name": t.name,
                            "description": t.description,
                            "parameters": t.parameters,
                        }
                    })
                })
                .collect();
            body["tools"] = json!(tlist);
        }

        let url = format!("{}/chat/completions", self.base_url);
        let mut req = self.client.post(&url).json(&body);
        if !self.api_key.trim().is_empty() {
            req = req.bearer_auth(self.api_key.trim());
        }

        let resp = req
            .send()
            .await
            .map_err(|source| ProviderError::http(self.provider_name(), source))?;
        let status = resp.status();
        let text_body = resp
            .text()
            .await
            .map_err(|source| ProviderError::http(self.provider_name(), source))?;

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

        let msg_obj =
            parsed
                .pointer("/choices/0/message")
                .ok_or_else(|| ProviderError::InvalidResponse {
                    provider: self.provider_name().into(),
                    message: "Campo choices[0].message ausente.".into(),
                })?;

        let content = msg_obj
            .get("content")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();

        let mut tool_calls = Vec::new();
        if let Some(arr) = msg_obj.get("tool_calls").and_then(Value::as_array) {
            for tc in arr {
                let id = tc
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let name = tc
                    .pointer("/function/name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let raw_args = tc
                    .pointer("/function/arguments")
                    .and_then(Value::as_str)
                    .unwrap_or("{}");
                let arguments = serde_json::from_str(raw_args).unwrap_or_else(|_| json!({}));
                if !name.is_empty() {
                    tool_calls.push(ToolCall {
                        id,
                        name,
                        arguments,
                        thought_signature: None,
                    });
                }
            }
        }

        Ok(LlmTurnResponse {
            text: content,
            tool_calls,
        })
    }
}
