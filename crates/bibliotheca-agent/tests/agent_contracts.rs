//! Testes de contrato (`wiremock`) para o Agente IA BYOK sandboxed estilo Codex.

use bibliotheca_agent::{
    AgentEngine, AgentRunOutcome, AnthropicProvider, GeminiProvider, LlmProvider,
    OpenAiCompatProvider, SandboxGuard, ToolContext,
};
use bibliotheca_core::onomastics::OnomasticsEngine;
use bibliotheca_core::organizer::TaxonomyRules;
use bibliotheca_sources::{BatchDownloader, SearchOptions};
use serde_json::json;
use tempfile::tempdir;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn make_ctx(lib_dir: &std::path::Path) -> ToolContext {
    let http = reqwest::Client::new();
    ToolContext {
        sandbox: SandboxGuard::new(lib_dir).unwrap(),
        onomastics: OnomasticsEngine::embedded(),
        taxonomy: TaxonomyRules::embedded(),
        http_client: http.clone(),
        downloader: BatchDownloader::new(http, 2, 1),
        catalog_db_path: lib_dir.join("catalog.redb"),
        vision_enabled: false,
        search_options: SearchOptions::default(),
    }
}

#[tokio::test]
async fn provedor_gemini_openai_e_anthropic_funcionam_com_mock() {
    let server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/v1beta/models/gemini-2.5-flash:generateContent"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "candidates": [{
                "content": { "parts": [{ "text": "OK_GEMINI" }] }
            }]
        })))
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "choices": [{ "message": { "content": "OK_OPENAI" } }]
        })))
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/v1/messages"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "content": [{ "type": "text", "text": "OK_ANTHROPIC" }]
        })))
        .mount(&server)
        .await;

    let cli = reqwest::Client::new();
    let g = GeminiProvider::new(cli.clone(), server.uri(), "gemini-2.5-flash", "k");
    assert_eq!(g.ping().await.unwrap(), "OK_GEMINI");

    let o = OpenAiCompatProvider::new(
        cli.clone(),
        format!("{}/v1", server.uri()),
        "gpt-4o-mini",
        "k",
    );
    assert_eq!(o.ping().await.unwrap(), "OK_OPENAI");

    let a = AnthropicProvider::new(cli, server.uri(), "claude-3-5-sonnet-latest", "k");
    assert_eq!(a.ping().await.unwrap(), "OK_ANTHROPIC");
}

#[tokio::test]
async fn loop_codex_pausa_em_acao_de_escrita_no_modo_hibrido() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "choices": [{
                "message": {
                    "content": "",
                    "tool_calls": [{
                        "id": "call_1",
                        "type": "function",
                        "function": {
                            "name": "aplicar_organizacao_renomeacao",
                            "arguments": "{\"descricao\":\"Teste\"}"
                        }
                    }]
                }
            }]
        })))
        .mount(&server)
        .await;

    let dir = tempdir().unwrap();
    let ctx = make_ctx(dir.path());
    let provider = OpenAiCompatProvider::new(
        reqwest::Client::new(),
        format!("{}/v1", server.uri()),
        "gpt-4o-mini",
        "key",
    );

    let engine = AgentEngine::new(false);
    let outcome = engine
        .run_prompt(&provider, &ctx, "Organize minha pasta", None)
        .await;
    match outcome {
        AgentRunOutcome::WaitingApproval { approval, .. } => {
            assert_eq!(approval.tool_call.name, "aplicar_organizacao_renomeacao");
        }
        other => panic!("Esperava WaitingApproval, obtive {other:?}"),
    }
}

#[tokio::test]
async fn sandbox_bloqueia_traversal_e_visao_respeita_opt_in() {
    let dir = tempdir().unwrap();
    let ctx_no_vision = make_ctx(dir.path());
    let res_trav = ctx_no_vision
        .execute(
            "inspecionar_pdf_local",
            &json!({ "caminho": "../secreto.pdf" }),
        )
        .await;
    assert!(res_trav.json_text.contains("fora da pasta"));

    let res_no_vis = ctx_no_vision
        .execute(
            "inspecionar_folha_de_rosto_visual",
            &json!({ "caminho": "doc.pdf" }),
        )
        .await;
    assert!(res_no_vis.json_text.contains("Ative a opção"));
}

#[tokio::test]
async fn loop_codex_executa_ferramenta_leitura_autonomamente() {
    let server = MockServer::start().await;
    let first = ResponseTemplate::new(200).set_body_json(json!({
        "choices": [{
            "message": {
                "content": "",
                "tool_calls": [{
                    "id": "call_read_1",
                    "type": "function",
                    "function": {
                        "name": "expandir_autor_filosofico",
                        "arguments": "{\"consulta\":\"Caetano\"}"
                    }
                }]
            }
        }]
    }));
    let second = ResponseTemplate::new(200).set_body_json(json!({
        "choices": [{
            "message": { "content": "Expansão concluída: Cajetanus, Thomas de Vio." }
        }]
    }));

    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(first)
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(second)
        .mount(&server)
        .await;

    let dir = tempdir().unwrap();
    let ctx = make_ctx(dir.path());
    let provider = OpenAiCompatProvider::new(
        reqwest::Client::new(),
        format!("{}/v1", server.uri()),
        "gpt-4o-mini",
        "key",
    );
    let engine = AgentEngine::new(false);
    match engine
        .run_prompt(&provider, &ctx, "Expanda Caetano", None)
        .await
    {
        AgentRunOutcome::Finished(text) => assert!(text.contains("Cajetanus")),
        other => panic!("Esperava Finished, obtive {other:?}"),
    }
}

#[tokio::test]
async fn resolve_approval_recusa_sem_alterar_disco() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "choices": [{
                "message": {
                    "content": "",
                    "tool_calls": [{
                        "id": "call_w",
                        "type": "function",
                        "function": {
                            "name": "aplicar_organizacao_renomeacao",
                            "arguments": "{\"descricao\":\"Mover\"}"
                        }
                    }]
                }
            }]
        })))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "choices": [{ "message": { "content": "Entendido, operação cancelada." } }]
        })))
        .mount(&server)
        .await;

    let dir = tempdir().unwrap();
    let ctx = make_ctx(dir.path());
    let provider = OpenAiCompatProvider::new(
        reqwest::Client::new(),
        format!("{}/v1", server.uri()),
        "gpt-4o-mini",
        "key",
    );
    let engine = AgentEngine::new(false);
    let outcome = engine.run_prompt(&provider, &ctx, "Organize", None).await;
    let AgentRunOutcome::WaitingApproval { approval, messages } = outcome else {
        panic!("Esperava WaitingApproval");
    };
    match engine
        .resolve_approval(&provider, &ctx, messages, approval, false, None)
        .await
    {
        AgentRunOutcome::Finished(text) => assert!(text.contains("cancelada")),
        other => panic!("Esperava Finished após recusa, obtive {other:?}"),
    }
}
