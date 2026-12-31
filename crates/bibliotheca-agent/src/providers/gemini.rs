//! Provedor **Google AI Studio (Gemini)** endurecido:
//! - Chave enviada via header `x-goog-api-key` (nunca na URL/query string);
//! - Erros HTTP sanitizados via `without_url()` (zero vazamento de segredos);
//! - Agrupamento de múltiplas `functionResponse` + imagens de visão no mesmo turno `user`
//!   e mesclagem de turnos consecutivos do mesmo papel;
//! - Concatenação de múltiplas instruções `system`;
//! - Coerção de `functionResponse.response` e `functionCall.args` para objeto JSON;
//! - Filtro de partes `thought: true` e preservação de `thoughtSignature`;
//! - Retry automático com backoff exponencial em HTTP 429/503 e falhas transitórias.

use std::time::Duration;

use reqwest::Client;
use serde_json::{json, Value};

use super::{
    ChatMessage, ImageAttachment, LlmProvider, LlmTurnResponse, MessageRole, ProviderError,
    ProviderResult, ToolCall, ToolSpec,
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
            base_url: base_url.into().trim().trim_end_matches('/').to_string(),
            model: model.into().trim().to_string(),
            api_key: api_key.into().trim().to_string(),
        }
    }
}

/// Adiciona um turno garantindo alternância estrita (mescla com o último turno se for do mesmo papel).
fn push_or_merge_turn(contents: &mut Vec<Value>, role: &str, mut parts: Vec<Value>) {
    if parts.is_empty() {
        return;
    }
    if let Some(last) = contents.last_mut() {
        if last.get("role").and_then(Value::as_str) == Some(role) {
            if let Some(existing_parts) = last.get_mut("parts").and_then(Value::as_array_mut) {
                existing_parts.append(&mut parts);
                return;
            }
        }
    }
    contents.push(json!({ "role": role, "parts": parts }));
}

/// Constrói `systemInstruction` e `contents` conforme o contrato estrito do Gemini `generateContent`.
fn build_gemini_contents(messages: &[ChatMessage]) -> (Option<Value>, Vec<Value>) {
    let mut system_texts: Vec<String> = Vec::new();
    let mut contents: Vec<Value> = Vec::new();
    let mut i = 0;

    while i < messages.len() {
        let msg = &messages[i];
        match msg.role {
            MessageRole::System => {
                if !msg.content.trim().is_empty() {
                    system_texts.push(msg.content.clone());
                }
                i += 1;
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
                push_or_merge_turn(&mut contents, "user", parts);
                i += 1;
            }
            MessageRole::Assistant => {
                let mut parts = Vec::new();
                if !msg.content.is_empty() {
                    parts.push(json!({ "text": msg.content }));
                }
                for tc in &msg.tool_calls {
                    let args_obj = match &tc.arguments {
                        Value::Object(_) => tc.arguments.clone(),
                        _ => json!({}),
                    };
                    let mut part = json!({
                        "functionCall": {
                            "name": tc.name,
                            "args": args_obj,
                        }
                    });
                    if let Some(ref sig) = tc.thought_signature {
                        part["thoughtSignature"] = json!(sig);
                    }
                    parts.push(part);
                }
                push_or_merge_turn(&mut contents, "model", parts);
                i += 1;
            }
            MessageRole::Tool => {
                // Agrupa TODAS as respostas de ferramenta consecutivas e eventuais imagens
                // em um único turno `user`, mantendo alternância estrita `model` <-> `user`.
                let mut parts = Vec::new();
                let mut collected_images: Vec<ImageAttachment> = Vec::new();

                while i < messages.len() && messages[i].role == MessageRole::Tool {
                    let tmsg = &messages[i];
                    let fn_name = tmsg.tool_name.clone().unwrap_or_else(|| "tool".into());
                    let parsed: Value = serde_json::from_str(&tmsg.content)
                        .unwrap_or_else(|_| json!({ "output": tmsg.content }));
                    let resp_obj = match parsed {
                        Value::Object(_) => parsed,
                        other => json!({ "result": other }),
                    };
                    parts.push(json!({
                        "functionResponse": {
                            "name": fn_name,
                            "response": resp_obj,
                        }
                    }));
                    collected_images.extend(tmsg.images.clone());
                    i += 1;
                }

                if !collected_images.is_empty() {
                    parts.push(json!({
                        "text": "Imagens das páginas renderizadas para inspeção visual:"
                    }));
                    for img in &collected_images {
                        parts.push(json!({
                            "inlineData": {
                                "mimeType": img.mime_type,
                                "data": img.base64_data,
                            }
                        }));
                    }
                }

                push_or_merge_turn(&mut contents, "user", parts);
            }
        }
    }

    let system_instruction = if system_texts.is_empty() {
        None
    } else {
        Some(json!({
            "parts": [{ "text": system_texts.join("\n\n") }]
        }))
    };

    (system_instruction, contents)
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
        if self.api_key.is_empty() {
            return Err(ProviderError::MissingKey(self.provider_name().into()));
        }

        let (system_instruction, contents) = build_gemini_contents(messages);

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

        // Chave enviada exclusivamente por header (nunca na URL).
        let url = format!(
            "{}/v1beta/models/{}:generateContent",
            self.base_url,
            urlencoding::encode(&self.model)
        );

        let backoff_secs = [2u64, 5u64, 10u64];
        let mut last_err: Option<ProviderError> = None;

        for attempt in 0..=backoff_secs.len() {
            let send_res = self
                .client
                .post(&url)
                .header("x-goog-api-key", &self.api_key)
                .json(&body)
                .send()
                .await;
            let resp = match send_res {
                Ok(r) => r,
                Err(source) => {
                    let is_transient = source.is_timeout() || source.is_connect();
                    let err = ProviderError::http(self.provider_name(), source);
                    if is_transient && attempt < backoff_secs.len() {
                        last_err = Some(err);
                        tokio::time::sleep(Duration::from_secs(backoff_secs[attempt])).await;
                        continue;
                    }
                    return Err(err);
                }
            };

            let status = resp.status();
            let text_body = resp
                .text()
                .await
                .map_err(|source| ProviderError::http(self.provider_name(), source))?;

            if status.as_u16() == 429 || status.as_u16() == 503 {
                let err = ProviderError::ApiStatus {
                    provider: self.provider_name().into(),
                    status: status.as_u16(),
                    body: text_body.clone(),
                };
                if attempt < backoff_secs.len() {
                    let wait_secs = parse_retry_delay_secs(&text_body)
                        .unwrap_or(backoff_secs[attempt])
                        .clamp(1, 20);
                    last_err = Some(err);
                    tokio::time::sleep(Duration::from_secs(wait_secs)).await;
                    continue;
                }
                return Err(err);
            }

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
            let mut pending_sig: Option<String> = None;

            if let Some(parts) = parsed
                .pointer("/candidates/0/content/parts")
                .and_then(Value::as_array)
            {
                for part in parts {
                    let is_thought = part
                        .get("thought")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let part_sig = part
                        .get("thoughtSignature")
                        .and_then(Value::as_str)
                        .map(ToOwned::to_owned);
                    if !is_thought {
                        if let Some(t) = part.get("text").and_then(Value::as_str) {
                            out_text.push(t.to_string());
                        }
                    }
                    if let Some(fc) = part.get("functionCall") {
                        let name = fc
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        let args = fc.get("args").cloned().unwrap_or_else(|| json!({}));
                        let thought_sig = part_sig.or_else(|| pending_sig.take());
                        if !name.is_empty() {
                            tool_calls.push(ToolCall {
                                id: format!("gem_{}", uuid::Uuid::new_v4().simple()),
                                name,
                                arguments: args,
                                thought_signature: thought_sig,
                            });
                        }
                    } else if part_sig.is_some() {
                        pending_sig = part_sig;
                    }
                }
            }

            return Ok(LlmTurnResponse {
                text: out_text.join("\n"),
                tool_calls,
            });
        }

        Err(last_err.unwrap_or_else(|| ProviderError::InvalidResponse {
            provider: self.provider_name().into(),
            message: "Tentativas esgotadas.".into(),
        }))
    }
}

fn parse_retry_delay_secs(body: &str) -> Option<u64> {
    if let Ok(v) = serde_json::from_str::<Value>(body) {
        if let Some(details) = v.pointer("/error/details").and_then(Value::as_array) {
            for d in details {
                if let Some(raw) = d.get("retryDelay").and_then(Value::as_str) {
                    let num = raw.trim_end_matches('s').parse::<f64>().ok()?;
                    return Some(num.ceil() as u64);
                }
            }
        }
    }
    None
}
