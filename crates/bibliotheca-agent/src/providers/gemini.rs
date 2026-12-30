//! Provedor **Google AI Studio (Gemini)** com suporte a function calling e visão (inlineData PNG).

use reqwest::Client;
use serde_json::{json, Value};

use super::{
    ChatMessage, LlmProvider, LlmTurnResponse, MessageRole, ProviderError, ProviderResult,
    ToolCall, ToolSpec,
};

pub struct GeminiProvider {
    client: Client,
    base_url: String,
    model: String,
    api_key: String,
}

impl GeminiProvider {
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

impl LlmProvider for GeminiProvider {
    fn provider_name(&self) -> &'static str {
        "Google AI Studio (Gemini)"
    }

    async fn complete(
        &self,
        messages: &[ChatMessage],
        tools: &[ToolSpec],
    ) -> ProviderResult<LlmTurnResponse> {
        if self.api_key.trim().is_empty() {
            return Err(ProviderError::MissingKey(self.provider_name().into()));
        }

        let mut system_instruction: Option<Value> = None;
        let mut contents: Vec<Value> = Vec::new();

        for msg in messages {
            match msg.role {
                MessageRole::System => {
                    system_instruction = Some(json!({
                        "parts": [{ "text": msg.content }]
                    }));
                }
                MessageRole::User => {
                    let mut parts = vec![json!({ "text": msg.content })];
                    for img in &msg.images {
                        parts.push(json!({
                            "inlineData": {
                                "mimeType": img.mime_type,
                                "data": img.base64_data,
                            }
                        }));
                    }
                    contents.push(json!({ "role": "user", "parts": parts }));
                }
                MessageRole::Assistant => {
                    let mut parts = Vec::new();
                    if !msg.content.is_empty() {
                        parts.push(json!({ "text": msg.content }));
                    }
                    for tc in &msg.tool_calls {
                        parts.push(json!({
                            "functionCall": {
                                "name": tc.name,
                                "args": tc.arguments,
                            }
                        }));
                    }
                    if !parts.is_empty() {
                        contents.push(json!({ "role": "model", "parts": parts }));
                    }
                }
                MessageRole::Tool => {
                    let fn_name = msg.tool_name.clone().unwrap_or_else(|| "tool".into());
                    let resp_val: Value = serde_json::from_str(&msg.content)
                        .unwrap_or_else(|_| json!({ "output": msg.content }));
                    let mut parts = vec![json!({
                        "functionResponse": {
                            "name": fn_name,
                            "response": resp_val,
                        }
                    })];
                    // Se a ferramenta retornou imagens (inspeção visual opt-in), anexa logo em seguida.
                    contents.push(json!({ "role": "function", "parts": parts }));
                    if !msg.images.is_empty() {
                        let mut img_parts = vec![
                            json!({ "text": "Imagens das páginas renderizadas para inspeção visual:" }),
                        ];
                        for img in &msg.images {
                            img_parts.push(json!({
                                "inlineData": {
                                    "mimeType": img.mime_type,
                                    "data": img.base64_data,
                                }
                            }));
                        }
                        parts = img_parts;
                        contents.push(json!({ "role": "user", "parts": parts }));
                    }
                }
            }
        }

        let mut body = json!({ "contents": contents });
        if let Some(sys) = system_instruction {
            body["systemInstruction"] = sys;
        }
        if !tools.is_empty() {
            let decls: Vec<Value> = tools
                .iter()
                .map(|t| {
                    json!({
                        "name": t.name,
                        "description": t.description,
                        "parameters": t.parameters,
                    })
                })
                .collect();
            body["tools"] = json!([{ "functionDeclarations": decls }]);
        }

        let url = format!(
            "{}/v1beta/models/{}:generateContent?key={}",
            self.base_url, self.model, self.api_key
        );

        let resp = self
            .client
            .post(&url)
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

        if let Some(parts) = parsed
            .pointer("/candidates/0/content/parts")
            .and_then(Value::as_array)
        {
            for part in parts {
                if let Some(t) = part.get("text").and_then(Value::as_str) {
                    out_text.push(t.to_string());
                }
                if let Some(fc) = part.get("functionCall") {
                    let name = fc
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let args = fc.get("args").cloned().unwrap_or_else(|| json!({}));
                    if !name.is_empty() {
                        tool_calls.push(ToolCall {
                            id: format!("gem_{}", uuid::Uuid::new_v4().simple()),
                            name,
                            arguments: args,
                        });
                    }
                }
            }
        }

        Ok(LlmTurnResponse {
            text: out_text.join("\n"),
            tool_calls,
        })
    }
}
