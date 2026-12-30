//! Camada do Agente IA opcional (BYOK — estilo Codex em sandbox segura) do **Bibliotheca**.

pub mod engine;
pub mod providers;
pub mod sandbox;
pub mod tools;

pub use engine::{AgentEngine, AgentEvent, AgentRunOutcome, PendingApproval};
pub use providers::{
    anthropic::AnthropicProvider, build_llm_client, gemini::GeminiProvider,
    openai_compat::OpenAiCompatProvider, ChatMessage, ImageAttachment, LlmProvider,
    LlmTurnResponse, MessageRole, ProviderError, ToolCall, ToolSpec,
};
pub use sandbox::{SandboxError, SandboxGuard};
pub use tools::{classify_tool, tool_specs, ToolAccess, ToolContext, ToolOutput};
