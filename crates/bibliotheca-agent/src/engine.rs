//! Loop do Agente IA sandboxed estilo Codex com pausa de aprovação segura
//! (preservando ferramentas irmãs pendentes no mesmo turno).

use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

use crate::providers::{ChatMessage, LlmProvider, ToolCall};
use crate::tools::{classify_tool, tool_specs, ToolAccess, ToolContext};

const SYSTEM_PROMPT: &str = r#"Você é o bibliotecário acadêmico do Bibliotheca, especialista em Filosofia Antiga, Patrística, Escolástica, Renascimento, Filosofia Moderna, Contemporânea e Luso-Brasileira.
Regras estritas:
1. Responda sempre em Português BR com rigor bibliográfico, concisão e precisão terminológica.
2. Trabalhe exclusivamente com arquivos PDF de domínio público e metadados bibliográficos.
3. Para pesquisas na internet, siga o fluxo rigoroso: use primeiro `expandir_autor_filosofico` e depois `buscar_acervos_pdf` (aproveitando múltiplas fontes e filtros de idioma/ano quando útil).
4. Para analisar a biblioteca local, use `listar_pdfs_biblioteca`, `consultar_catalogo_local`, `inspecionar_pdf_local` e `analisar_lacunas_serie`.
5. Todas as operações de arquivo ocorrem exclusivamente dentro da pasta da biblioteca (sandbox). Nunca tente acessar caminhos externos nem contornar bloqueios da sandbox.
6. Nunca invente volumes, datas, títulos ou URLs que não tenham sido retornados pelas ferramentas. Copie CADA URL (inclusive `/details/...` e `viewer_url`) caractere por caractere da saída JSON da ferramenta — jamais combine nomes de arquivos locais com IDs remotos.
7. Se você editar metadados de um PDF, inspecione-o novamente antes de citar tamanho ou SHA-256 final."#;

/// Solicitação pendente de aprovação explícita do usuário antes de ação de escrita.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingApproval {
    pub tool_call: ToolCall,
    pub human_summary: String,
}

/// Eventos em tempo real emitidos pelo motor do agente para a GUI e a CLI.
#[derive(Debug, Clone)]
pub enum AgentEvent {
    Pensando { step: usize },
    ChamandoFerramenta { name: String, args_preview: String },
    ResultadoFerramenta { name: String, summary: String },
    AguardandoAprovacao { approval: PendingApproval },
    RespostaFinal { text: String },
    Erro { message: String },
}

/// Estado resumido após uma execução do agente.
#[derive(Debug)]
pub enum AgentRunOutcome {
    Finished(String),
    WaitingApproval {
        approval: PendingApproval,
        messages: Vec<ChatMessage>,
        remaining_tool_calls: Vec<ToolCall>,
    },
    MaxStepsReached,
    Error(String),
}

/// Motor conversacional multi-turno estilo Codex.
pub struct AgentEngine {
    pub auto_approve_writes: bool,
    pub max_steps: usize,
}

impl Default for AgentEngine {
    fn default() -> Self {
        Self {
            auto_approve_writes: false,
            max_steps: 12,
        }
    }
}

impl AgentEngine {
    pub fn new(auto_approve_writes: bool) -> Self {
        Self {
            auto_approve_writes,
            max_steps: 12,
        }
    }

    pub fn with_max_steps(mut self, max_steps: usize) -> Self {
        self.max_steps = max_steps.max(1);
        self
    }

    /// Inicia um novo turno de atendimento a partir do pedido do usuário.
    pub async fn run_prompt<P: LlmProvider>(
        &self,
        provider: &P,
        ctx: &ToolContext,
        user_prompt: &str,
        events: Option<&mpsc::UnboundedSender<AgentEvent>>,
    ) -> AgentRunOutcome {
        let messages = vec![
            ChatMessage::system(SYSTEM_PROMPT),
            ChatMessage::user(user_prompt),
        ];
        self.continue_loop(provider, ctx, messages, Vec::new(), events)
            .await
    }

    /// Retoma a execução após o usuário aprovar (ou recusar) uma ação de escrita pendente,
    /// drenando todas as chamadas irmãs restantes no mesmo turno antes do próximo `complete`.
    #[allow(clippy::too_many_arguments)]
    pub async fn resolve_approval<P: LlmProvider>(
        &self,
        provider: &P,
        ctx: &ToolContext,
        mut messages: Vec<ChatMessage>,
        approval: PendingApproval,
        remaining_tool_calls: Vec<ToolCall>,
        approved: bool,
        events: Option<&mpsc::UnboundedSender<AgentEvent>>,
    ) -> AgentRunOutcome {
        let tc = approval.tool_call;
        if approved {
            let output = ctx.execute(&tc.name, &tc.arguments).await;
            if let Ok(db) = ctx.open_catalog() {
                let _ =
                    db.log_ai_action(&tc.name, &tc.arguments.to_string(), &output.summary, true);
            }
            if let Some(tx) = events {
                let _ = tx.send(AgentEvent::ResultadoFerramenta {
                    name: tc.name.clone(),
                    summary: output.summary.clone(),
                });
            }
            messages.push(ChatMessage::tool_result(
                tc.id,
                tc.name,
                output.json_text,
                output.images,
            ));
        } else {
            if let Ok(db) = ctx.open_catalog() {
                let _ = db.log_ai_action(
                    &tc.name,
                    &tc.arguments.to_string(),
                    "Recusado pelo usuário",
                    false,
                );
            }
            messages.push(ChatMessage::tool_result(
                tc.id,
                tc.name,
                serde_json::json!({ "status": "recusado_pelo_usuario" }).to_string(),
                Vec::new(),
            ));
        }
        self.continue_loop(provider, ctx, messages, remaining_tool_calls, events)
            .await
    }

    async fn continue_loop<P: LlmProvider>(
        &self,
        provider: &P,
        ctx: &ToolContext,
        mut messages: Vec<ChatMessage>,
        mut pending_calls: Vec<ToolCall>,
        events: Option<&mpsc::UnboundedSender<AgentEvent>>,
    ) -> AgentRunOutcome {
        let specs = tool_specs(ctx.vision_enabled);

        for step in 1..=self.max_steps {
            // Se ainda restam chamadas irmãs de um turno interrompido por aprovação, executa-as antes de chamar o LLM.
            let batch = if !pending_calls.is_empty() {
                std::mem::take(&mut pending_calls)
            } else {
                if let Some(tx) = events {
                    let _ = tx.send(AgentEvent::Pensando { step });
                }

                let turn = match provider.complete(&messages, &specs).await {
                    Ok(t) => t,
                    Err(e) => {
                        let msg = e.to_string();
                        if let Some(tx) = events {
                            let _ = tx.send(AgentEvent::Erro {
                                message: msg.clone(),
                            });
                        }
                        return AgentRunOutcome::Error(msg);
                    }
                };

                if turn.tool_calls.is_empty() {
                    if let Some(tx) = events {
                        let _ = tx.send(AgentEvent::RespostaFinal {
                            text: turn.text.clone(),
                        });
                    }
                    return AgentRunOutcome::Finished(turn.text);
                }

                messages.push(ChatMessage::assistant(
                    turn.text.clone(),
                    turn.tool_calls.clone(),
                ));
                turn.tool_calls
            };

            let mut iter = batch.into_iter();
            while let Some(tc) = iter.next() {
                let access = classify_tool(&tc.name);
                if access == ToolAccess::WriteRequiresApproval && !self.auto_approve_writes {
                    let remaining_tool_calls: Vec<ToolCall> = iter.collect();
                    let approval = PendingApproval {
                        human_summary: describe_write_action(&tc),
                        tool_call: tc,
                    };
                    if let Some(tx) = events {
                        let _ = tx.send(AgentEvent::AguardandoAprovacao {
                            approval: approval.clone(),
                        });
                    }
                    return AgentRunOutcome::WaitingApproval {
                        approval,
                        messages,
                        remaining_tool_calls,
                    };
                }

                if let Some(tx) = events {
                    let _ = tx.send(AgentEvent::ChamandoFerramenta {
                        name: tc.name.clone(),
                        args_preview: tc.arguments.to_string(),
                    });
                }
                let output = ctx.execute(&tc.name, &tc.arguments).await;
                if let Ok(db) = ctx.open_catalog() {
                    let _ = db.log_ai_action(
                        &tc.name,
                        &tc.arguments.to_string(),
                        &output.summary,
                        self.auto_approve_writes && access == ToolAccess::WriteRequiresApproval,
                    );
                }
                if let Some(tx) = events {
                    let _ = tx.send(AgentEvent::ResultadoFerramenta {
                        name: tc.name.clone(),
                        summary: output.summary.clone(),
                    });
                }
                messages.push(ChatMessage::tool_result(
                    tc.id,
                    tc.name,
                    output.json_text,
                    output.images,
                ));
            }
        }

        if let Some(tx) = events {
            let _ = tx.send(AgentEvent::Erro {
                message: "Limite máximo de etapas atingido.".into(),
            });
        }
        AgentRunOutcome::MaxStepsReached
    }
}

fn describe_write_action(tc: &ToolCall) -> String {
    match tc.name.as_str() {
        "enfileirar_downloads_pdf" => {
            let n = tc
                .arguments
                .get("itens")
                .and_then(serde_json::Value::as_array)
                .map(|a| a.len())
                .unwrap_or(0);
            format!("Baixar {n} PDF(s) diretamente para a pasta da biblioteca.")
        }
        "editar_metadados_pdf" => {
            let p = tc
                .arguments
                .get("caminho")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("PDF");
            format!("Atualizar metadados Info do arquivo '{p}'.")
        }
        "aplicar_organizacao_renomeacao" => {
            "Aplicar plano de organização e renomeação dos PDFs na biblioteca (com Undo salvo)."
                .into()
        }
        "desfazer_ultimo_lote" => {
            "Reverter lote de organização/renomeação salvo no catálogo.".into()
        }
        other => format!("Executar ação de escrita '{other}'."),
    }
}
