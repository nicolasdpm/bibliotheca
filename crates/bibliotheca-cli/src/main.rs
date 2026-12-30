//! Interface de linha de comando (CLI) em Português BR para o **Bibliotheca**.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use anyhow::{Context, Result};
use bibliotheca_agent::{
    build_llm_client, AgentEngine, AgentEvent, AgentRunOutcome, AnthropicProvider, GeminiProvider,
    OpenAiCompatProvider, SandboxGuard, ToolContext,
};
use bibliotheca_core::{
    analyze_series_gaps, apply_organization_plan, audit_pdf, export_bibtex, export_csv,
    export_markdown, export_ris, extract_division_and_year, plan_organization,
    undo_organization_batch, write_pdf_metadata, AiProviderKind, AppConfig, CatalogDb,
    ExportRecord, OnomasticsEngine, PdfMetadataPatch, SecretStore, SeriesEntry, TaxonomyRules,
    KEY_ANTHROPIC, KEY_DPLA, KEY_EUROPEANA, KEY_GOOGLE_AI_STUDIO, KEY_GOOGLE_BOOKS,
    KEY_OPENAI_COMPAT,
};
use bibliotheca_sources::{
    build_http_client, search_all, BatchDownloader, DownloadTask, SearchOptions, SourceKind,
};
use clap::{Parser, Subcommand, ValueEnum};
use tokio::sync::mpsc;
use walkdir::WalkDir;

#[derive(Parser)]
#[command(
    name = "bibliotheca",
    version,
    about = "Bibliotheca — Buscador, inspetor forense e organizador de PDFs filosóficos (100% Rust puro)"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Expande um autor filosófico em variações vernáculas, latinas e genitivas (sem IA)
    Expandir {
        consulta: String,
        #[arg(long)]
        json: bool,
    },

    /// Busca PDFs de domínio público em paralelo nos acervos cadastrados
    Buscar {
        consulta: String,
        /// Fontes separadas por vírgula (ia,gallica,mdz,gbooks,openlibrary,prdl,hathitrust,europeana,dpla)
        #[arg(long)]
        fontes: Option<String>,
        /// Limite de resultados por fonte
        #[arg(long, default_value_t = 15)]
        limite: usize,
        /// Retorna apenas PDFs com download direto em lote
        #[arg(long)]
        somente_direto: bool,
        /// Filtro de idioma (ex.: la, pt, en, fr, de, el)
        #[arg(long)]
        idioma: Option<String>,
        /// Ano mínimo
        #[arg(long)]
        ano_min: Option<u16>,
        /// Ano máximo
        #[arg(long)]
        ano_max: Option<u16>,
        #[arg(long)]
        json: bool,
    },

    /// Baixa um PDF diretamente com retomada HTTP Range e auditoria forense automática
    Baixar {
        url: String,
        #[arg(long)]
        destino: PathBuf,
        #[arg(long)]
        rotulo: Option<String>,
    },

    /// Audita a saúde forense de um PDF local (páginas, palavras/pág., SHA-256 e metadados)
    Inspecionar {
        arquivo: PathBuf,
        #[arg(long)]
        json: bool,
    },

    /// Edita atomicamente os metadados Info de um PDF local
    Metadados {
        arquivo: PathBuf,
        #[arg(long)]
        titulo: Option<String>,
        #[arg(long)]
        autor: Option<String>,
        #[arg(long)]
        assunto: Option<String>,
        #[arg(long)]
        palavras_chave: Option<String>,
    },

    /// Organiza e renomeia PDFs de uma pasta (Dry-Run por padrão; use --aplicar para executar)
    Organizar {
        pasta: PathBuf,
        /// Executa a movimentação real e registra lote de Undo no catálogo local
        #[arg(long)]
        aplicar: bool,
        #[arg(long)]
        json: bool,
    },

    /// Reverte um lote de organização previamente aplicado
    Desfazer {
        #[arg(long)]
        lote_id: Option<i64>,
    },

    /// Analisa lacunas (Gap Report) em uma pasta local de PDFs multivolume
    Lacunas {
        pasta: PathBuf,
        #[arg(long)]
        json: bool,
    },

    /// Exporta o catálogo de uma pasta local em BibTeX, RIS, CSV ou Markdown
    Exportar {
        pasta: PathBuf,
        #[arg(long, value_enum, default_value_t = ExportFormat::Bibtex)]
        formato: ExportFormat,
        #[arg(short, long)]
        saida: PathBuf,
    },

    /// Executa o Agente IA opcional (BYOK) em sandbox restrita à pasta da biblioteca
    Agente {
        pedido: String,
        #[arg(long)]
        pasta: Option<PathBuf>,
        #[arg(long)]
        auto_aprovar: bool,
    },

    /// Gerencia configurações e chaves de API no cofre nativo do sistema
    Config {
        #[command(subcommand)]
        action: ConfigAction,
    },
}

#[derive(Copy, Clone, ValueEnum)]
enum ExportFormat {
    Bibtex,
    Ris,
    Csv,
    Md,
}

#[derive(Subcommand)]
enum ConfigAction {
    /// Mostra as configurações atuais e quais chaves estão presentes no cofre
    Mostrar,
    /// Define uma chave de API no cofre seguro do sistema
    DefinirChave {
        /// Nome: gemini | openai | anthropic | gbooks | europeana | dpla
        servico: String,
        valor: String,
    },
    /// Remove uma chave de API do cofre seguro
    RemoverChave { servico: String },
    /// Define a pasta padrão da biblioteca
    DefinirPasta { pasta: PathBuf },
}

fn map_secret_key(service: &str) -> Result<&'static str> {
    match service.trim().to_ascii_lowercase().as_str() {
        "gemini" | "google_ai_studio" => Ok(KEY_GOOGLE_AI_STUDIO),
        "openai" | "openai_compat" | "openrouter" | "groq" | "deepseek" => Ok(KEY_OPENAI_COMPAT),
        "anthropic" | "claude" => Ok(KEY_ANTHROPIC),
        "gbooks" | "google_books" => Ok(KEY_GOOGLE_BOOKS),
        "europeana" => Ok(KEY_EUROPEANA),
        "dpla" => Ok(KEY_DPLA),
        other => anyhow::bail!(
            "Serviço desconhecido: '{other}'. Use: gemini, openai, anthropic, gbooks, europeana ou dpla."
        ),
    }
}

fn collect_pdfs(root: &Path) -> Vec<PathBuf> {
    WalkDir::new(root)
        .max_depth(8)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
        .map(|e| e.into_path())
        .filter(|p| {
            p.extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
        })
        .collect()
}

fn load_onomastics() -> OnomasticsEngine {
    let custom = AppConfig::custom_onomastics_path();
    OnomasticsEngine::load_with_custom(Some(&custom))
        .unwrap_or_else(|_| OnomasticsEngine::embedded())
}

fn load_taxonomy() -> TaxonomyRules {
    let custom = AppConfig::custom_taxonomy_path();
    TaxonomyRules::load_with_custom(Some(&custom)).unwrap_or_else(|_| TaxonomyRules::embedded())
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_target(false)
        .init();

    let cli = Cli::parse();
    let cfg = AppConfig::load().unwrap_or_default();
    let secrets = SecretStore::native();

    match cli.command {
        Commands::Expandir { consulta, json } => {
            let eng = load_onomastics();
            let ex = eng.expand_query(&consulta);
            if json {
                println!("{}", serde_json::to_string_pretty(&ex)?);
            } else {
                println!("Consulta original: {}", ex.original);
                if let Some(c) = &ex.canonical_author {
                    println!("Autor canônico:    {c}");
                }
                if let Some(s) = &ex.school {
                    println!("Escola:            {s}");
                }
                if let Some(f) = &ex.suggested_folder {
                    println!("Subpasta sugerida: {f}");
                }
                println!(
                    "Variantes ({}):     {}",
                    ex.author_variants.len(),
                    ex.author_variants.join(" · ")
                );
                if !ex.work_terms.is_empty() {
                    println!("Termos de obra:    {}", ex.work_terms);
                }
                if !ex.known_works.is_empty() {
                    println!("Obras principais:  {}", ex.known_works.join("; "));
                }
                println!("Consultas de busca:");
                for q in &ex.search_queries {
                    println!("  - {q}");
                }
            }
        }

        Commands::Buscar {
            consulta,
            fontes,
            limite,
            somente_direto,
            idioma,
            ano_min,
            ano_max,
            json,
        } => {
            let eng = load_onomastics();
            let ex = eng.expand_query(&consulta);
            let mut opts = SearchOptions {
                limit_per_source: limite,
                only_direct_pdf: somente_direto,
                year_min: ano_min,
                year_max: ano_max,
                language_filter: idioma,
                google_books_api_key: secrets.get(KEY_GOOGLE_BOOKS).ok().flatten(),
                europeana_api_key: secrets.get(KEY_EUROPEANA).ok().flatten(),
                dpla_api_key: secrets.get(KEY_DPLA).ok().flatten(),
                ..Default::default()
            };
            if let Some(raw_sources) = fontes {
                let picked: Vec<SourceKind> = raw_sources
                    .split(',')
                    .filter_map(SourceKind::from_code)
                    .collect();
                if !picked.is_empty() {
                    opts.sources = picked;
                }
            }
            let client = build_http_client(25);
            let result = search_all(&client, &consulta, &ex.search_queries, &opts).await;
            if json {
                println!("{}", serde_json::to_string_pretty(&result)?);
            } else {
                println!(
                    "Busca: '{}' | {} consulta(s) | {} resultado(s)",
                    result.query,
                    result.executed_queries.len(),
                    result.candidates.len()
                );
                for st in &result.source_statuses {
                    let flag = if st.ok { "OK" } else { "AVISO" };
                    println!(
                        "  [{flag:5}] {:16} -> {:3} itens{}",
                        st.source.label_pt(),
                        st.count,
                        st.message
                            .as_deref()
                            .map(|m| format!(" ({m})"))
                            .unwrap_or_default()
                    );
                }
                println!();
                for (i, c) in result.candidates.iter().take(40).enumerate() {
                    let yr = c.year.map(|y| y.to_string()).unwrap_or_else(|| "—".into());
                    let div = if c.division.is_empty() {
                        "—".into()
                    } else {
                        c.division.format_code()
                    };
                    println!(
                        "{:02}. [{} | {}] {} — {} ({yr}, {div})",
                        i + 1,
                        c.source.short_code(),
                        c.download_mode.label_pt(),
                        c.primary_author(),
                        c.title
                    );
                    if let Some(url) = &c.pdf_url {
                        println!("    PDF: {url}");
                    } else if let Some(v) = &c.viewer_url {
                        println!("    Ver: {v}");
                    }
                }
                if !result.gap_reports.is_empty() {
                    println!("\nLacunas detectadas (Gap Report):");
                    for g in &result.gap_reports {
                        println!(
                            "  - {} / {}: presentes={:?}, faltantes={:?}",
                            g.author, g.work_title, g.present_numbers, g.missing_numbers
                        );
                    }
                }
            }
        }

        Commands::Baixar {
            url,
            destino,
            rotulo,
        } => {
            let client = build_http_client(120);
            let dl = BatchDownloader::new(client, 2, 1);
            let task = DownloadTask {
                id: "cli_dl".into(),
                label: rotulo.unwrap_or_else(|| destino.to_string_lossy().into_owned()),
                url,
                destination: destino.clone(),
                cancel: Arc::new(AtomicBool::new(false)),
            };
            let audit = dl.download_one(task, None).await?;
            println!(
                "Download concluído: {}\n  Páginas: {} | {:.1} pal./pág. | Status: {} | SHA-256: {}",
                destino.display(),
                audit.page_count,
                audit.words_per_page,
                audit.classification.label_pt(),
                audit.sha256
            );
        }

        Commands::Inspecionar { arquivo, json } => {
            let report = audit_pdf(&arquivo)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!("Arquivo:       {}", report.path.display());
                println!("Tamanho:       {} bytes", report.size_bytes);
                println!("SHA-256:       {}", report.sha256);
                println!("Páginas:       {}", report.page_count);
                println!(
                    "Palavras/pág.: {:.1} (amostra: {} págs.)",
                    report.words_per_page, report.pages_sampled
                );
                println!("Classificação: {}", report.classification.label_pt());
                println!(
                    "Título Info:   {}",
                    report.metadata.title.as_deref().unwrap_or("—")
                );
                println!(
                    "Autor Info:    {}",
                    report.metadata.author.as_deref().unwrap_or("—")
                );
                println!(
                    "Assunto Info:  {}",
                    report.metadata.subject.as_deref().unwrap_or("—")
                );
                for w in &report.warnings {
                    println!("  [AVISO] {w}");
                }
            }
        }

        Commands::Metadados {
            arquivo,
            titulo,
            autor,
            assunto,
            palavras_chave,
        } => {
            let updated = write_pdf_metadata(
                &arquivo,
                &PdfMetadataPatch {
                    title: titulo,
                    author: autor,
                    subject: assunto,
                    keywords: palavras_chave,
                    creator: Some("Bibliotheca".into()),
                },
            )?;
            println!("Metadados atualizados em {}:", arquivo.display());
            println!("  Título:   {}", updated.title.as_deref().unwrap_or("—"));
            println!("  Autor:    {}", updated.author.as_deref().unwrap_or("—"));
            println!("  Assunto:  {}", updated.subject.as_deref().unwrap_or("—"));
            println!("  Keywords: {}", updated.keywords.as_deref().unwrap_or("—"));
        }

        Commands::Organizar {
            pasta,
            aplicar,
            json,
        } => {
            let pdfs = collect_pdfs(&pasta);
            let onom = load_onomastics();
            let rules = load_taxonomy();
            let plan = plan_organization(&pasta, &pdfs, &onom, &rules);

            if !aplicar {
                if json {
                    println!("{}", serde_json::to_string_pretty(&plan)?);
                } else {
                    println!(
                        "Plano Dry-Run em '{}': {} arquivo(s), {} ação(ões), {} conflito(s).",
                        pasta.display(),
                        plan.operations.len(),
                        plan.actionable_count,
                        plan.conflicts_count
                    );
                    for op in &plan.operations {
                        let st = if op.already_organized {
                            "OK"
                        } else if op.conflict {
                            "CONFLITO"
                        } else {
                            "MOVER"
                        };
                        println!(
                            "  [{st:8}] {} -> {}",
                            op.src_path.display(),
                            op.dst_path.display()
                        );
                    }
                    println!(
                        "\nNenhum arquivo foi alterado. Reexecute com --aplicar para executar."
                    );
                }
            } else {
                let db = CatalogDb::open(&AppConfig::catalog_db_path())?;
                let rep = apply_organization_plan(&plan, &db, "Organização via CLI")?;
                if json {
                    println!("{}", serde_json::to_string_pretty(&rep)?);
                } else {
                    println!(
                        "Organização aplicada! Movidos: {} | Conflitos ignorados: {} | Já organizados: {} | Lote Undo: {:?}",
                        rep.moved_count, rep.skipped_conflicts, rep.skipped_already_ok, rep.batch_id
                    );
                }
            }
        }

        Commands::Desfazer { lote_id } => {
            let db = CatalogDb::open(&AppConfig::catalog_db_path())?;
            let id = match lote_id {
                Some(x) => x,
                None => db
                    .latest_active_undo_batch_id()?
                    .context("Nenhum lote ativo para desfazer.")?,
            };
            let n = undo_organization_batch(id, &db)?;
            println!("Lote #{id} revertido com sucesso ({n} arquivo(s) restaurado(s)).");
        }

        Commands::Lacunas { pasta, json } => {
            let pdfs = collect_pdfs(&pasta);
            let onom = load_onomastics();
            let mut entries = Vec::new();
            for p in pdfs {
                let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("");
                let (div, _) = extract_division_and_year(stem);
                if div.primary_number().is_none() {
                    continue;
                }
                let author = onom
                    .match_author(stem)
                    .map(|(e, _)| e.canonical.clone())
                    .unwrap_or_else(|| "Autor Desconhecido".into());
                let title = stem.to_string();
                entries.push(SeriesEntry {
                    series_key: format!("local::{author}"),
                    author,
                    work_title: title.clone(),
                    division: div,
                    label: title,
                });
            }
            let reports = analyze_series_gaps(&entries);
            if json {
                println!("{}", serde_json::to_string_pretty(&reports)?);
            } else if reports.is_empty() {
                println!(
                    "Nenhuma série multivolume com lacuna detectada em '{}'.",
                    pasta.display()
                );
            } else {
                for r in &reports {
                    println!(
                        "- {} | presentes={:?} | faltantes={:?} | duplicados={:?}",
                        r.author, r.present_numbers, r.missing_numbers, r.duplicate_numbers
                    );
                }
            }
        }

        Commands::Exportar {
            pasta,
            formato,
            saida,
        } => {
            let pdfs = collect_pdfs(&pasta);
            let onom = load_onomastics();
            let mut recs = Vec::new();
            for (idx, p) in pdfs.iter().enumerate() {
                let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("Obra");
                let (div, year) = extract_division_and_year(stem);
                let author = onom
                    .match_author(stem)
                    .map(|(e, _)| e.canonical.clone())
                    .unwrap_or_else(|| "Autor Desconhecido".into());
                recs.push(ExportRecord {
                    id: format!("local_{}", idx + 1),
                    author,
                    title: stem.to_string(),
                    year,
                    publisher_or_place: String::new(),
                    source: "Biblioteca Local".into(),
                    url_or_path: p.to_string_lossy().into_owned(),
                    language: String::new(),
                    volume: div.format_code(),
                    pages: None,
                });
            }
            let content = match formato {
                ExportFormat::Bibtex => export_bibtex(&recs),
                ExportFormat::Ris => export_ris(&recs),
                ExportFormat::Csv => export_csv(&recs),
                ExportFormat::Md => export_markdown(&recs),
            };
            std::fs::write(&saida, content)?;
            println!(
                "Exportados {} registro(s) para '{}'.",
                recs.len(),
                saida.display()
            );
        }

        Commands::Agente {
            pedido,
            pasta,
            auto_aprovar,
        } => {
            let lib_dir = pasta.unwrap_or_else(|| cfg.library_dir.clone());
            let sandbox = SandboxGuard::new(&lib_dir)?;
            let http = build_http_client(30);
            let ctx = ToolContext {
                sandbox,
                onomastics: load_onomastics(),
                taxonomy: load_taxonomy(),
                http_client: http.clone(),
                downloader: BatchDownloader::new(http, cfg.max_concurrent_downloads, 1),
                catalog_db_path: AppConfig::catalog_db_path(),
                vision_enabled: cfg.ai_vision_enabled,
                search_options: SearchOptions {
                    google_books_api_key: secrets.get(KEY_GOOGLE_BOOKS).ok().flatten(),
                    europeana_api_key: secrets.get(KEY_EUROPEANA).ok().flatten(),
                    dpla_api_key: secrets.get(KEY_DPLA).ok().flatten(),
                    ..Default::default()
                },
            };
            let engine = AgentEngine::new(auto_aprovar || cfg.ai_auto_approve_in_library);
            let llm_client = build_llm_client();
            let key = secrets
                .get(cfg.ai_provider.secret_key_name())
                .ok()
                .flatten()
                .unwrap_or_default();

            let (tx, mut rx) = mpsc::unbounded_channel();
            tokio::spawn(async move {
                while let Some(ev) = rx.recv().await {
                    match ev {
                        AgentEvent::Pensando { step } => eprintln!("[Etapa {step}] Analisando..."),
                        AgentEvent::ChamandoFerramenta { name, .. } => {
                            eprintln!("  -> Ferramenta: {name}")
                        }
                        AgentEvent::ResultadoFerramenta { name, summary } => {
                            eprintln!("  <- {name}: {summary}")
                        }
                        AgentEvent::AguardandoAprovacao { approval } => {
                            eprintln!("\n[APROVAÇÃO NECESSÁRIA] {}", approval.human_summary);
                        }
                        AgentEvent::Erro { message } => eprintln!("[ERRO] {message}"),
                        AgentEvent::RespostaFinal { .. } => {}
                    }
                }
            });

            let outcome = match cfg.ai_provider {
                AiProviderKind::GoogleAiStudio => {
                    let p = GeminiProvider::new(llm_client, &cfg.ai_base_url, &cfg.ai_model, key);
                    engine.run_prompt(&p, &ctx, &pedido, Some(&tx)).await
                }
                AiProviderKind::OpenAiCompat => {
                    let p =
                        OpenAiCompatProvider::new(llm_client, &cfg.ai_base_url, &cfg.ai_model, key);
                    engine.run_prompt(&p, &ctx, &pedido, Some(&tx)).await
                }
                AiProviderKind::Anthropic => {
                    let p =
                        AnthropicProvider::new(llm_client, &cfg.ai_base_url, &cfg.ai_model, key);
                    engine.run_prompt(&p, &ctx, &pedido, Some(&tx)).await
                }
            };
            match outcome {
                AgentRunOutcome::Finished(text) => println!("\n{text}"),
                AgentRunOutcome::WaitingApproval { approval, .. } => {
                    println!(
                        "\nExecução pausada aguardando aprovação:\n  {}\nUse a GUI ou reexecute com --auto-aprovar.",
                        approval.human_summary
                    );
                }
                AgentRunOutcome::MaxStepsReached => {
                    println!("\nLimite máximo de etapas atingido.");
                }
            }
        }

        Commands::Config { action } => match action {
            ConfigAction::Mostrar => {
                println!(
                    "Arquivo config:    {}",
                    AppConfig::config_file_path().display()
                );
                println!("Pasta biblioteca:  {}", cfg.library_dir.display());
                println!("Tema GUI:          {:?}", cfg.theme);
                println!(
                    "Provedor IA:       {} ({})",
                    cfg.ai_provider.label_pt(),
                    cfg.ai_model
                );
                println!("Auto-aprovar IA:   {}", cfg.ai_auto_approve_in_library);
                println!("Visão folha rosto: {}", cfg.ai_vision_enabled);
                println!("Chaves no cofre:");
                for (label, k) in [
                    ("Google AI Studio", KEY_GOOGLE_AI_STUDIO),
                    ("OpenAI-Compatível", KEY_OPENAI_COMPAT),
                    ("Anthropic", KEY_ANTHROPIC),
                    ("Google Books", KEY_GOOGLE_BOOKS),
                    ("Europeana", KEY_EUROPEANA),
                    ("DPLA", KEY_DPLA),
                ] {
                    println!(
                        "  - {:18}: {}",
                        label,
                        if secrets.has_key(k) {
                            "configurada"
                        } else {
                            "ausente"
                        }
                    );
                }
            }
            ConfigAction::DefinirChave { servico, valor } => {
                let k = map_secret_key(&servico)?;
                secrets.set(k, &valor)?;
                println!("Chave salva com segurança no cofre do sistema ({servico}).");
            }
            ConfigAction::RemoverChave { servico } => {
                let k = map_secret_key(&servico)?;
                secrets.delete(k)?;
                println!("Chave removida do cofre ({servico}).");
            }
            ConfigAction::DefinirPasta { pasta } => {
                let mut updated = cfg;
                updated.library_dir = pasta.clone();
                updated.save()?;
                println!("Pasta padrão atualizada para: {}", pasta.display());
            }
        },
    }

    Ok(())
}
