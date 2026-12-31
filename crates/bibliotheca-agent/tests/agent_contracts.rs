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
    let AgentRunOutcome::WaitingApproval {
        approval,
        messages,
        remaining_tool_calls,
    } = outcome
    else {
        panic!("Esperava WaitingApproval");
    };
    match engine
        .resolve_approval(
            &provider,
            &ctx,
            messages,
            approval,
            remaining_tool_calls,
            false,
            None,
        )
        .await
    {
        AgentRunOutcome::Finished(text) => assert!(text.contains("cancelada")),
        other => panic!("Esperava Finished após recusa, obtive {other:?}"),
    }
}

#[tokio::test]
async fn gemini_agrupa_multiplas_respostas_embrulha_array_e_preserva_thought_signature() {
    use bibliotheca_agent::{ChatMessage, ToolCall};

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1beta/models/gemini-3.5-flash-lite:generateContent"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "candidates": [{
                "content": {
                    "parts": [
                        { "thought": true, "text": "pensamento interno secreto" },
                        {
                            "functionCall": { "name": "expandir_autor_filosofico", "args": { "consulta": "Caetano" } },
                            "thoughtSignature": "sig_abc_123"
                        },
                        { "text": "Vou verificar." }
                    ]
                }
            }]
        })))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1beta/models/gemini-3.5-flash-lite:generateContent"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "candidates": [{
                "content": {
                    "parts": [{ "text": "OK_FINAL" }]
                }
            }]
        })))
        .mount(&server)
        .await;

    let prov = GeminiProvider::new(
        reqwest::Client::new(),
        server.uri(),
        "gemini-3.5-flash-lite",
        "key",
    );

    // 1. Verifica filtro de `thought: true` e captura de `thoughtSignature`.
    let r1 = prov
        .complete(&[ChatMessage::user("oi")], &[])
        .await
        .unwrap();
    assert!(!r1.text.contains("pensamento interno"));
    assert_eq!(r1.text, "Vou verificar.");
    assert_eq!(r1.tool_calls.len(), 1);
    assert_eq!(
        r1.tool_calls[0].thought_signature.as_deref(),
        Some("sig_abc_123")
    );

    // 2. Verifica agrupamento de 2 respostas de ferramenta + embrulho de Array em {"result": [...]}.
    let msgs = vec![
        ChatMessage::user("Compare dois autores"),
        ChatMessage::assistant(
            "",
            vec![
                ToolCall {
                    id: "c1".into(),
                    name: "expandir_autor_filosofico".into(),
                    arguments: json!({ "consulta": "Ficino" }),
                    thought_signature: Some("sig_abc_123".into()),
                },
                ToolCall {
                    id: "c2".into(),
                    name: "consultar_catalogo_local".into(),
                    arguments: json!({ "consulta": "Ficino" }),
                    thought_signature: None,
                },
            ],
        ),
        ChatMessage::tool_result(
            "c1",
            "expandir_autor_filosofico",
            "{\"ok\":true}",
            Vec::new(),
        ),
        ChatMessage::tool_result(
            "c2",
            "consultar_catalogo_local",
            "[{\"title\":\"A\"}]",
            Vec::new(),
        ),
    ];
    let r2 = prov.complete(&msgs, &[]).await.unwrap();
    assert_eq!(r2.text, "OK_FINAL");

    let reqs = server.received_requests().await.unwrap();
    let payload: serde_json::Value = serde_json::from_slice(&reqs[1].body).unwrap();
    let contents = payload["contents"].as_array().unwrap();
    // [user, model, user(2 functionResponse agrupados)]
    assert_eq!(contents.len(), 3);
    assert_eq!(
        contents[1]["parts"][0]["thoughtSignature"].as_str(),
        Some("sig_abc_123")
    );
    let fn_parts = contents[2]["parts"].as_array().unwrap();
    assert_eq!(fn_parts.len(), 2);
    assert_eq!(
        fn_parts[1]["functionResponse"]["response"]["result"][0]["title"].as_str(),
        Some("A")
    );
}

#[tokio::test]
async fn resolve_approval_preserva_ferramentas_irmas_pendentes() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "choices": [{
                "message": {
                    "content": "",
                    "tool_calls": [
                        {
                            "id": "call_r1",
                            "type": "function",
                            "function": {
                                "name": "expandir_autor_filosofico",
                                "arguments": "{\"consulta\":\"Ficino\"}"
                            }
                        },
                        {
                            "id": "call_w1",
                            "type": "function",
                            "function": {
                                "name": "aplicar_organizacao_renomeacao",
                                "arguments": "{\"descricao\":\"Lote 1\"}"
                            }
                        },
                        {
                            "id": "call_w2",
                            "type": "function",
                            "function": {
                                "name": "desfazer_ultimo_lote",
                                "arguments": "{}"
                            }
                        }
                    ]
                }
            }]
        })))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "choices": [{ "message": { "content": "Tudo tratado." } }]
        })))
        .mount(&server)
        .await;

    let dir = tempdir().unwrap();
    let ctx = make_ctx(dir.path());
    let prov = OpenAiCompatProvider::new(
        reqwest::Client::new(),
        format!("{}/v1", server.uri()),
        "gpt-4o-mini",
        "key",
    );
    let engine = AgentEngine::new(false);

    // 1ª pausa: deve parar em `call_w1` e preservar `call_w2`
    let o1 = engine.run_prompt(&prov, &ctx, "Teste irmãos", None).await;
    let AgentRunOutcome::WaitingApproval {
        approval: a1,
        messages: m1,
        remaining_tool_calls: rem1,
    } = o1
    else {
        panic!("Esperava 1ª pausa");
    };
    assert_eq!(a1.tool_call.name, "aplicar_organizacao_renomeacao");
    assert_eq!(rem1.len(), 1);
    assert_eq!(rem1[0].name, "desfazer_ultimo_lote");

    // Ao recusar `call_w1`, deve pausar novamente em `call_w2` (sem descartar!)
    let o2 = engine
        .resolve_approval(&prov, &ctx, m1, a1, rem1, false, None)
        .await;
    let AgentRunOutcome::WaitingApproval {
        approval: a2,
        messages: m2,
        remaining_tool_calls: rem2,
    } = o2
    else {
        panic!("Esperava 2ª pausa para irmã pendente");
    };
    assert_eq!(a2.tool_call.name, "desfazer_ultimo_lote");
    assert!(rem2.is_empty());

    // Ao recusar `call_w2`, conclui com as 3 tool responses presentes
    let o3 = engine
        .resolve_approval(&prov, &ctx, m2, a2, rem2, false, None)
        .await;
    match o3 {
        AgentRunOutcome::Finished(t) => assert!(t.contains("Tudo tratado")),
        other => panic!("Esperava Finished, obtive {other:?}"),
    }
}

#[tokio::test]
async fn ferramenta_listar_pdfs_biblioteca_funciona_na_sandbox() {
    let dir = tempdir().unwrap();
    std::fs::write(dir.path().join("teste.pdf"), b"%PDF-1.4 dummy").unwrap();
    let ctx = make_ctx(dir.path());
    let out = ctx.execute("listar_pdfs_biblioteca", &json!({})).await;
    assert!(out.json_text.contains("teste.pdf"));
    assert!(out.json_text.contains("\"total_pdfs\": 1"));
}
