//! Contratos comuns dos provedores LLM (Google AI Studio, OpenAI-compatível e Anthropic).

use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

pub mod anthropic;
pub mod gemini;
pub mod openai_compat;

#[derive(Debug, Error)]
pub enum ProviderError {
    #[error("Erro HTTP ao comunicar com {provider}: {message}")]
    Http { provider: String, message: String },

    #[error("API de {provider} retornou status {status}: {body}")]
    ApiStatus {
        provider: String,
        status: u16,
        body: String,
    },

    #[error("Resposta inválida de {provider}: {message}")]
    InvalidResponse { provider: String, message: String },

    #[error("Chave de API ausente para {0}. Configure nas Configurações.")]
    MissingKey(String),
}

impl ProviderError {
    /// Remove qualquer URL/query string (evitando vazamento de chaves em mensagens de erro).
    pub fn http(provider: impl Into<String>, source: reqwest::Error) -> Self {
        Self::Http {
            provider: provider.into(),
            message: source.without_url().to_string(),
        }
    }
}

pub type ProviderResult<T> = std::result::Result<T, ProviderError>;

/// Papel de uma mensagem na conversa multi-turno do agente.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MessageRole {
    System,
    User,
    Assistant,
    Tool,
}

/// Imagem opcional em base64 (PNG) para análise visual opt-in de folhas de rosto.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImageAttachment {
    pub mime_type: String,
    pub base64_data: String,
    pub label: String,
}

/// Chamada de ferramenta solicitada pelo modelo.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: Value,
    /// Assinatura de raciocínio exigida por modelos Gemini 2.5+/3.x ao reenviar `functionCall`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thought_signature: Option<String>,
}

/// Mensagem unificada trocada entre o loop do agente e qualquer provedor LLM.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: MessageRole,
    pub content: String,
    #[serde(default)]
    pub tool_calls: Vec<ToolCall>,
    pub tool_call_id: Option<String>,
    pub tool_name: Option<String>,
    #[serde(default)]
    pub images: Vec<ImageAttachment>,
}

impl ChatMessage {
    pub fn system(content: impl Into<String>) -> Self {
        Self {
            role: MessageRole::System,
            content: content.into(),
            tool_calls: Vec::new(),
            tool_call_id: None,
            tool_name: None,
            images: Vec::new(),
        }
    }

    pub fn user(content: impl Into<String>) -> Self {
        Self {
            role: MessageRole::User,
            content: content.into(),
            tool_calls: Vec::new(),
            tool_call_id: None,
            tool_name: None,
            images: Vec::new(),
        }
    }

    pub fn assistant(content: impl Into<String>, tool_calls: Vec<ToolCall>) -> Self {
        Self {
            role: MessageRole::Assistant,
            content: content.into(),
            tool_calls,
            tool_call_id: None,
            tool_name: None,
            images: Vec::new(),
        }
    }

    pub fn tool_result(
        tool_call_id: impl Into<String>,
        tool_name: impl Into<String>,
        content: impl Into<String>,
        images: Vec<ImageAttachment>,
    ) -> Self {
        Self {
            role: MessageRole::Tool,
            content: content.into(),
            tool_calls: Vec::new(),
            tool_call_id: Some(tool_call_id.into()),
            tool_name: Some(tool_name.into()),
            images,
        }
    }
}

/// Definição declarativa (JSON Schema) de uma ferramenta exposta ao agente.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    pub parameters: Value,
}

/// Resposta normalizada de um turno do provedor LLM.
#[derive(Debug, Clone)]
pub struct LlmTurnResponse {
    pub text: String,
    pub tool_calls: Vec<ToolCall>,
}

/// Constrói cliente HTTP com timeout adequado para modelos de raciocínio/visão.
pub fn build_llm_client() -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent("Bibliotheca-Agent/0.1")
        .timeout(Duration::from_secs(90))
        .build()
        .expect("Falha ao criar cliente HTTP do agente")
}

/// Interface unificada para provedores BYOK.
#[allow(async_fn_in_trait)]
pub trait LlmProvider: Send + Sync {
    fn provider_name(&self) -> &'static str;

    async fn complete(
        &self,
        messages: &[ChatMessage],
        tools: &[ToolSpec],
    ) -> ProviderResult<LlmTurnResponse>;

    /// Teste rápido de conectividade (sem uso de ferramentas).
    async fn ping(&self) -> ProviderResult<String> {
        let resp = self
            .complete(&[ChatMessage::user("Responda apenas: OK")], &[])
            .await?;
        Ok(resp.text)
    }
}
