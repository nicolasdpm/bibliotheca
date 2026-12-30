//! Interface desktop nativa do **Bibliotheca** em Rust puro (`eframe`/`egui` + `hayro`).
//! Visual sóbrio estilo Zed / RustyFiles (Dark Grafite padrão + Light Papel Editorial).

mod pdf_viewer;
mod theme;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use bibliotheca_agent::{
    build_llm_client, AgentEngine, AgentEvent, AgentRunOutcome, AnthropicProvider, ChatMessage,
    GeminiProvider, OpenAiCompatProvider, PendingApproval, SandboxGuard, ToolContext,
};
use bibliotheca_core::{
    analyze_series_gaps, apply_organization_plan, audit_pdf, build_normalized_filename,
    export_bibtex, export_csv, export_markdown, export_ris, extract_division_and_year,
    plan_organization, undo_organization_batch, write_pdf_metadata, AiProviderKind, AppConfig,
    AppTheme, CatalogDb, ExpandedQuery, ExportRecord, OnomasticsEngine, OrganizationPlan,
    PdfAuditReport, PdfClassification, PdfMetadataPatch, SecretStore, SeriesEntry, SeriesGapReport,
    TaxonomyRules, KEY_ANTHROPIC, KEY_DPLA, KEY_EUROPEANA, KEY_GOOGLE_AI_STUDIO, KEY_GOOGLE_BOOKS,
    KEY_OPENAI_COMPAT,
};
use bibliotheca_sources::{
    build_http_client, search_all, AggregatedSearchResult, BatchDownloader, DownloadEvent,
    DownloadMode, DownloadTask, SearchCandidate, SearchOptions, SourceKind,
};
use egui::{Margin, RichText, Rounding, Stroke};
use pdf_viewer::PdfViewerState;
use theme::{apply_theme, badge, primary_button, Palette};
use tokio::sync::mpsc;
use walkdir::WalkDir;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActiveView {
    Busca,
    Agente,
    Biblioteca,
    Downloads,
    Lacunas,
    Configuracoes,
}

#[derive(Debug, Clone)]
struct DownloadItemState {
    label: String,
    destination: PathBuf,
    downloaded: u64,
    total: Option<u64>,
    speed_bps: f64,
    status: String,
    done: bool,
    failed: bool,
    cancel: Arc<AtomicBool>,
}

#[derive(Debug, Clone)]
struct AgentLogLine {
    kind: &'static str,
    text: String,
}

enum BgMessage {
    SearchDone(Result<AggregatedSearchResult, String>),
    LibraryScanned(Vec<(PathBuf, PdfAuditReport, String)>),
    AgentEvent(AgentEvent),
    AgentOutcome(AgentRunOutcome),
    DownloadEvent(DownloadEvent),
    ApiTestResult(String, Result<String, String>),
}

struct BibliothecaApp {
    rt: tokio::runtime::Handle,
    config: AppConfig,
    secrets: SecretStore,
    onomastics: OnomasticsEngine,
    taxonomy: TaxonomyRules,

    active_view: ActiveView,
    status_line: String,
    bg_tx: mpsc::UnboundedSender<BgMessage>,
    bg_rx: mpsc::UnboundedReceiver<BgMessage>,

    // Busca
    query_input: String,
    expanded: Option<ExpandedQuery>,
    disabled_variants: HashSet<String>,
    filter_only_direct: bool,
    filter_lang: String,
    filter_year_min: String,
    filter_year_max: String,
    searching: bool,
    search_result: Option<AggregatedSearchResult>,
    selected_candidates: HashSet<String>,
    selected_candidate_id: Option<String>,

    // Agente IA (BYOK estilo Codex)
    agent_input: String,
    agent_running: bool,
    agent_log: Vec<AgentLogLine>,
    pending_approval: Option<(PendingApproval, Vec<ChatMessage>)>,

    // Biblioteca local & Inspetor
    library_search: String,
    library_items: Vec<(PathBuf, PdfAuditReport, String)>,
    scanning_library: bool,
    org_plan: Option<OrganizationPlan>,
    last_undo_batch: Option<i64>,

    // Inspetor + PDF Viewer
    show_inspector: bool,
    inspector_audit: Option<PdfAuditReport>,
    meta_title: String,
    meta_author: String,
    meta_subject: String,
    meta_keywords: String,
    pdf_viewer: PdfViewerState,

    // Downloads
    downloads: HashMap<String, DownloadItemState>,
    download_order: Vec<String>,

    // Lacunas
    local_gaps: Vec<SeriesGapReport>,

    // Campos temporários de API nas Configurações (jamais persistidos em texto puro)
    key_inputs: HashMap<&'static str, String>,
    api_test_status: Option<String>,
}

impl BibliothecaApp {
    fn new(rt: tokio::runtime::Handle) -> Self {
        let config = AppConfig::load().unwrap_or_default();
        let secrets = SecretStore::native();
        let onomastics =
            OnomasticsEngine::load_with_custom(Some(&AppConfig::custom_onomastics_path()))
                .unwrap_or_else(|_| OnomasticsEngine::embedded());
        let taxonomy = TaxonomyRules::load_with_custom(Some(&AppConfig::custom_taxonomy_path()))
            .unwrap_or_else(|_| TaxonomyRules::embedded());
        let (bg_tx, bg_rx) = mpsc::unbounded_channel();

        let last_undo_batch = CatalogDb::open(&AppConfig::catalog_db_path())
            .ok()
            .and_then(|db| db.latest_active_undo_batch_id().ok().flatten());

        Self {
            rt,
            config,
            secrets,
            onomastics,
            taxonomy,
            active_view: ActiveView::Busca,
            status_line: "Pronto · Motor determinístico ativo (100% offline-ready, somente PDF)."
                .into(),
            bg_tx,
            bg_rx,
            query_input: String::new(),
            expanded: None,
            disabled_variants: HashSet::new(),
            filter_only_direct: false,
            filter_lang: String::new(),
            filter_year_min: String::new(),
            filter_year_max: String::new(),
            searching: false,
            search_result: None,
            selected_candidates: HashSet::new(),
            selected_candidate_id: None,
            agent_input: String::new(),
            agent_running: false,
            agent_log: Vec::new(),
            pending_approval: None,
            library_search: String::new(),
            library_items: Vec::new(),
            scanning_library: false,
            org_plan: None,
            last_undo_batch,
            show_inspector: true,
            inspector_audit: None,
            meta_title: String::new(),
            meta_author: String::new(),
            meta_subject: String::new(),
            meta_keywords: String::new(),
            pdf_viewer: PdfViewerState::default(),
            downloads: HashMap::new(),
            download_order: Vec::new(),
            local_gaps: Vec::new(),
            key_inputs: HashMap::new(),
            api_test_status: None,
        }
    }

    fn refresh_expansion(&mut self) {
        let q = self.query_input.trim().to_string();
        if q.is_empty() {
            self.expanded = None;
            self.disabled_variants.clear();
            return;
        }
        self.expanded = Some(self.onomastics.expand_query(&q));
        self.disabled_variants.clear();
    }

    fn start_search(&mut self) {
        let q = self.query_input.trim().to_string();
        if q.is_empty() || self.searching {
            return;
        }
        if self.expanded.as_ref().map(|e| e.original.as_str()) != Some(q.as_str()) {
            self.refresh_expansion();
        }
        let queries: Vec<String> = match &self.expanded {
            Some(ex) => {
                let mut active: Vec<String> = ex
                    .author_variants
                    .iter()
                    .filter(|v| !self.disabled_variants.contains(*v))
                    .map(|v| {
                        if ex.work_terms.is_empty() {
                            v.clone()
                        } else {
                            format!("{v} {}", ex.work_terms)
                        }
                    })
                    .take(4)
                    .collect();
                if active.is_empty() {
                    active.push(q.clone());
                }
                active
            }
            None => vec![q.clone()],
        };

        let mut sources = Vec::new();
        let es = &self.config.enabled_sources;
        if es.internet_archive {
            sources.push(SourceKind::InternetArchive);
        }
        if es.gallica {
            sources.push(SourceKind::Gallica);
        }
        if es.mdz {
            sources.push(SourceKind::Mdz);
        }
        if es.google_books {
            sources.push(SourceKind::GoogleBooks);
        }
        if es.open_library {
            sources.push(SourceKind::OpenLibrary);
        }
        if es.prdl {
            sources.push(SourceKind::Prdl);
        }
        if es.hathitrust {
            sources.push(SourceKind::HathiTrust);
        }
        if es.europeana {
            sources.push(SourceKind::Europeana);
        }
        if es.dpla {
            sources.push(SourceKind::Dpla);
        }

        let opts = SearchOptions {
            sources,
            limit_per_source: 15,
            only_direct_pdf: self.filter_only_direct,
            year_min: self.filter_year_min.trim().parse().ok(),
            year_max: self.filter_year_max.trim().parse().ok(),
            language_filter: {
                let l = self.filter_lang.trim().to_string();
                if l.is_empty() {
                    None
                } else {
                    Some(l)
                }
            },
            google_books_api_key: self.secrets.get(KEY_GOOGLE_BOOKS).ok().flatten(),
            europeana_api_key: self.secrets.get(KEY_EUROPEANA).ok().flatten(),
            dpla_api_key: self.secrets.get(KEY_DPLA).ok().flatten(),
        };

        self.searching = true;
        self.status_line = format!("Buscando '{}' em {} acervo(s)...", q, opts.sources.len());
        let tx = self.bg_tx.clone();
        self.rt.spawn(async move {
            let client = build_http_client(25);
            let res = search_all(&client, &q, &queries, &opts).await;
            let _ = tx.send(BgMessage::SearchDone(Ok(res)));
        });
    }

    fn enqueue_candidate_download(&mut self, cand: &SearchCandidate) {
        let Some(ref url) = cand.pdf_url else {
            return;
        };
        let fname = build_normalized_filename(
            cand.primary_author(),
            &cand.title,
            if cand.division.is_empty() {
                None
            } else {
                Some(&cand.division)
            },
            cand.edition_or_place.as_deref(),
            cand.year,
        );
        let dst = self.config.library_dir.join(&fname);
        let id = uuid::Uuid::new_v4().to_string();
        let cancel = Arc::new(AtomicBool::new(false));
        let label = format!("{} — {}", cand.primary_author(), cand.title);

        self.downloads.insert(
            id.clone(),
            DownloadItemState {
                label: label.clone(),
                destination: dst.clone(),
                downloaded: 0,
                total: None,
                speed_bps: 0.0,
                status: "Na fila...".into(),
                done: false,
                failed: false,
                cancel: cancel.clone(),
            },
        );
        self.download_order.insert(0, id.clone());
        self.status_line = format!("Download enfileirado: {fname}");

        let task = DownloadTask {
            id,
            label,
            url: url.clone(),
            destination: dst,
            cancel,
        };
        let max_conc = self.config.max_concurrent_downloads;
        let tx = self.bg_tx.clone();
        self.rt.spawn(async move {
            let client = build_http_client(120);
            let dl = BatchDownloader::new(client, max_conc, 1);
            let (ev_tx, mut ev_rx) = mpsc::unbounded_channel();
            let fwd_tx = tx.clone();
            tokio::spawn(async move {
                while let Some(ev) = ev_rx.recv().await {
                    let _ = fwd_tx.send(BgMessage::DownloadEvent(ev));
                }
            });
            let _ = dl.download_one(task, Some(&ev_tx)).await;
        });
    }

    fn scan_library(&mut self) {
        if self.scanning_library {
            return;
        }
        let root = self.config.library_dir.clone();
        if !root.exists() {
            self.status_line = format!("Pasta da biblioteca não existe ainda: {}", root.display());
            return;
        }
        self.scanning_library = true;
        self.status_line = format!("Auditando PDFs em {}...", root.display());
        let onom = self.onomastics.clone();
        let tx = self.bg_tx.clone();

        self.rt.spawn_blocking(move || {
            let mut items = Vec::new();
            let db = CatalogDb::open(&AppConfig::catalog_db_path()).ok();
            for entry in WalkDir::new(&root)
                .max_depth(8)
                .into_iter()
                .filter_map(|e| e.ok())
                .filter(|e| e.file_type().is_file())
            {
                let p = entry.into_path();
                if !p
                    .extension()
                    .and_then(|s| s.to_str())
                    .is_some_and(|s| s.eq_ignore_ascii_case("pdf"))
                {
                    continue;
                }
                if let Ok(audit) = audit_pdf(&p) {
                    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("");
                    let (div, yr) = extract_division_and_year(stem);
                    let (author, school) = match onom.match_author(stem) {
                        Some((e, _)) => (e.canonical.clone(), e.school.clone()),
                        None => (
                            audit
                                .metadata
                                .author
                                .clone()
                                .unwrap_or_else(|| "Autor Desconhecido".into()),
                            "Geral".into(),
                        ),
                    };
                    if let Some(ref catalog) = db {
                        let _ = catalog.upsert_local_file(
                            &audit,
                            &author,
                            audit.metadata.title.as_deref().unwrap_or(stem),
                            &school,
                            "",
                            yr,
                            &div.format_code(),
                        );
                    }
                    items.push((p, audit, school));
                }
            }
            let _ = tx.send(BgMessage::LibraryScanned(items));
        });
    }

    fn open_in_inspector(&mut self, path: &Path) {
        self.show_inspector = true;
        self.pdf_viewer.open_pdf(path);
        if let Ok(rep) = audit_pdf(path) {
            self.meta_title = rep.metadata.title.clone().unwrap_or_default();
            self.meta_author = rep.metadata.author.clone().unwrap_or_default();
            self.meta_subject = rep.metadata.subject.clone().unwrap_or_default();
            self.meta_keywords = rep.metadata.keywords.clone().unwrap_or_default();
            self.inspector_audit = Some(rep);
        }
    }

    fn send_agent_prompt(&mut self, prompt: String) {
        if prompt.trim().is_empty() || self.agent_running {
            return;
        }
        self.agent_running = true;
        self.agent_log.push(AgentLogLine {
            kind: "user",
            text: prompt.clone(),
        });
        let cfg = self.config.clone();
        let onom = self.onomastics.clone();
        let tax = self.taxonomy.clone();
        let key = self
            .secrets
            .get(cfg.ai_provider.secret_key_name())
            .ok()
            .flatten()
            .unwrap_or_default();
        let gb_key = self.secrets.get(KEY_GOOGLE_BOOKS).ok().flatten();
        let eu_key = self.secrets.get(KEY_EUROPEANA).ok().flatten();
        let dpla_key = self.secrets.get(KEY_DPLA).ok().flatten();
        let tx = self.bg_tx.clone();

        self.rt.spawn(async move {
            let Ok(sandbox) = SandboxGuard::new(&cfg.library_dir) else {
                let _ = tx.send(BgMessage::AgentOutcome(AgentRunOutcome::Finished(
                    "Não foi possível inicializar a sandbox da pasta da biblioteca.".into(),
                )));
                return;
            };
            let http = build_http_client(30);
            let ctx = ToolContext {
                sandbox,
                onomastics: onom,
                taxonomy: tax,
                http_client: http.clone(),
                downloader: BatchDownloader::new(http, cfg.max_concurrent_downloads, 1),
                catalog_db_path: AppConfig::catalog_db_path(),
                vision_enabled: cfg.ai_vision_enabled,
                search_options: SearchOptions {
                    google_books_api_key: gb_key,
                    europeana_api_key: eu_key,
                    dpla_api_key: dpla_key,
                    ..Default::default()
                },
            };
            let engine = AgentEngine::new(cfg.ai_auto_approve_in_library);
            let (ev_tx, mut ev_rx) = mpsc::unbounded_channel();
            let fwd = tx.clone();
            tokio::spawn(async move {
                while let Some(ev) = ev_rx.recv().await {
                    let _ = fwd.send(BgMessage::AgentEvent(ev));
                }
            });
            let llm_cli = build_llm_client();
            let outcome = match cfg.ai_provider {
                AiProviderKind::GoogleAiStudio => {
                    let p = GeminiProvider::new(llm_cli, &cfg.ai_base_url, &cfg.ai_model, key);
                    engine.run_prompt(&p, &ctx, &prompt, Some(&ev_tx)).await
                }
                AiProviderKind::OpenAiCompat => {
                    let p =
                        OpenAiCompatProvider::new(llm_cli, &cfg.ai_base_url, &cfg.ai_model, key);
                    engine.run_prompt(&p, &ctx, &prompt, Some(&ev_tx)).await
                }
                AiProviderKind::Anthropic => {
                    let p = AnthropicProvider::new(llm_cli, &cfg.ai_base_url, &cfg.ai_model, key);
                    engine.run_prompt(&p, &ctx, &prompt, Some(&ev_tx)).await
                }
            };
            let _ = tx.send(BgMessage::AgentOutcome(outcome));
        });
    }

    fn resolve_agent_approval(&mut self, approved: bool) {
        let Some((approval, messages)) = self.pending_approval.take() else {
            return;
        };
        self.agent_running = true;
        self.agent_log.push(AgentLogLine {
            kind: "status",
            text: if approved {
                format!("Aprovado pelo usuário: {}", approval.human_summary)
            } else {
                format!("Recusado pelo usuário: {}", approval.human_summary)
            },
        });
        let cfg = self.config.clone();
        let onom = self.onomastics.clone();
        let tax = self.taxonomy.clone();
        let key = self
            .secrets
            .get(cfg.ai_provider.secret_key_name())
            .ok()
            .flatten()
            .unwrap_or_default();
        let tx = self.bg_tx.clone();

        self.rt.spawn(async move {
            let Ok(sandbox) = SandboxGuard::new(&cfg.library_dir) else {
                return;
            };
            let http = build_http_client(30);
            let ctx = ToolContext {
                sandbox,
                onomastics: onom,
                taxonomy: tax,
                http_client: http.clone(),
                downloader: BatchDownloader::new(http, cfg.max_concurrent_downloads, 1),
                catalog_db_path: AppConfig::catalog_db_path(),
                vision_enabled: cfg.ai_vision_enabled,
                search_options: SearchOptions::default(),
            };
            let engine = AgentEngine::new(cfg.ai_auto_approve_in_library);
            let (ev_tx, mut ev_rx) = mpsc::unbounded_channel();
            let fwd = tx.clone();
            tokio::spawn(async move {
                while let Some(ev) = ev_rx.recv().await {
                    let _ = fwd.send(BgMessage::AgentEvent(ev));
                }
            });
            let llm_cli = build_llm_client();
            let outcome = match cfg.ai_provider {
                AiProviderKind::GoogleAiStudio => {
                    let p = GeminiProvider::new(llm_cli, &cfg.ai_base_url, &cfg.ai_model, key);
                    engine
                        .resolve_approval(&p, &ctx, messages, approval, approved, Some(&ev_tx))
                        .await
                }
                AiProviderKind::OpenAiCompat => {
                    let p =
                        OpenAiCompatProvider::new(llm_cli, &cfg.ai_base_url, &cfg.ai_model, key);
                    engine
                        .resolve_approval(&p, &ctx, messages, approval, approved, Some(&ev_tx))
                        .await
                }
                AiProviderKind::Anthropic => {
                    let p = AnthropicProvider::new(llm_cli, &cfg.ai_base_url, &cfg.ai_model, key);
                    engine
                        .resolve_approval(&p, &ctx, messages, approval, approved, Some(&ev_tx))
                        .await
                }
            };
            let _ = tx.send(BgMessage::AgentOutcome(outcome));
        });
    }

    fn drain_bg(&mut self, ctx: &egui::Context) {
        self.pdf_viewer.poll(ctx);
        while let Ok(msg) = self.bg_rx.try_recv() {
            match msg {
                BgMessage::SearchDone(Ok(res)) => {
                    self.searching = false;
                    self.status_line = format!(
                        "Busca concluída: {} resultado(s) ({} série(s) com lacunas).",
                        res.candidates.len(),
                        res.gap_reports.len()
                    );
                    self.search_result = Some(res);
                }
                BgMessage::SearchDone(Err(e)) => {
                    self.searching = false;
                    self.status_line = format!("Erro na busca: {e}");
                }
                BgMessage::LibraryScanned(items) => {
                    self.scanning_library = false;
                    // Calcula Gap Report local
                    let mut entries = Vec::new();
                    for (p, _, _) in &items {
                        let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("");
                        let (div, _) = extract_division_and_year(stem);
                        if div.primary_number().is_none() {
                            continue;
                        }
                        let author = self
                            .onomastics
                            .match_author(stem)
                            .map(|(e, _)| e.canonical.clone())
                            .unwrap_or_else(|| "Autor Desconhecido".into());
                        entries.push(SeriesEntry {
                            series_key: format!("local::{author}"),
                            author,
                            work_title: stem.to_string(),
                            division: div,
                            label: stem.to_string(),
                        });
                    }
                    self.local_gaps = analyze_series_gaps(&entries);
                    self.status_line = format!(
                        "Biblioteca auditada: {} PDF(s) · {} série(s) analisada(s).",
                        items.len(),
                        self.local_gaps.len()
                    );
                    self.library_items = items;
                }
                BgMessage::DownloadEvent(ev) => match ev {
                    DownloadEvent::Iniciado {
                        id,
                        total_bytes,
                        resumed_from,
                        ..
                    } => {
                        if let Some(d) = self.downloads.get_mut(&id) {
                            d.total = total_bytes;
                            d.downloaded = resumed_from;
                            d.status = if resumed_from > 0 {
                                "Retomando...".into()
                            } else {
                                "Baixando...".into()
                            };
                        }
                    }
                    DownloadEvent::Progresso {
                        id,
                        downloaded_bytes,
                        total_bytes,
                        bytes_per_sec,
                    } => {
                        if let Some(d) = self.downloads.get_mut(&id) {
                            d.downloaded = downloaded_bytes;
                            d.total = total_bytes;
                            d.speed_bps = bytes_per_sec;
                        }
                    }
                    DownloadEvent::Concluido { id, path, audit } => {
                        if let Some(d) = self.downloads.get_mut(&id) {
                            d.done = true;
                            d.status = format!(
                                "Concluído ({} págs · {})",
                                audit.page_count,
                                audit.classification.label_pt()
                            );
                            d.destination = path.clone();
                        }
                        self.status_line =
                            format!("Download concluído e auditado: {}", path.display());
                    }
                    DownloadEvent::Cancelado { id } => {
                        if let Some(d) = self.downloads.get_mut(&id) {
                            d.failed = true;
                            d.status = "Cancelado".into();
                        }
                    }
                    DownloadEvent::Erro { id, message } => {
                        if let Some(d) = self.downloads.get_mut(&id) {
                            d.failed = true;
                            d.status = format!("Erro: {message}");
                        }
                    }
                },
                BgMessage::AgentEvent(ev) => match ev {
                    AgentEvent::Pensando { step } => {
                        self.agent_log.push(AgentLogLine {
                            kind: "status",
                            text: format!("Etapa {step}: analisando..."),
                        });
                    }
                    AgentEvent::ChamandoFerramenta { name, .. } => {
                        self.agent_log.push(AgentLogLine {
                            kind: "tool",
                            text: format!("→ {name}"),
                        });
                    }
                    AgentEvent::ResultadoFerramenta { name, summary } => {
                        self.agent_log.push(AgentLogLine {
                            kind: "tool_ok",
                            text: format!("← {name}: {summary}"),
                        });
                    }
                    AgentEvent::AguardandoAprovacao { .. } => {}
                    AgentEvent::RespostaFinal { text } => {
                        self.agent_log.push(AgentLogLine {
                            kind: "assistant",
                            text,
                        });
                    }
                    AgentEvent::Erro { message } => {
                        self.agent_log.push(AgentLogLine {
                            kind: "err",
                            text: message,
                        });
                    }
                },
                BgMessage::AgentOutcome(outcome) => {
                    self.agent_running = false;
                    if let AgentRunOutcome::WaitingApproval { approval, messages } = outcome {
                        self.pending_approval = Some((approval, messages));
                    }
                }
                BgMessage::ApiTestResult(name, res) => {
                    self.api_test_status = Some(match res {
                        Ok(reply) => format!(
                            "✓ {name} respondeu: {}",
                            reply.chars().take(48).collect::<String>()
                        ),
                        Err(e) => format!("✗ {name} falhou: {e}"),
                    });
                }
            }
            ctx.request_repaint();
        }
    }

    fn export_candidates(&mut self, fmt: &str) {
        let Some(ref res) = self.search_result else {
            return;
        };
        let picked: Vec<&SearchCandidate> = if self.selected_candidates.is_empty() {
            res.candidates.iter().collect()
        } else {
            res.candidates
                .iter()
                .filter(|c| self.selected_candidates.contains(&c.source_id))
                .collect()
        };
        let recs: Vec<ExportRecord> = picked
            .iter()
            .map(|c| ExportRecord {
                id: c.source_id.clone(),
                author: c.primary_author().to_string(),
                title: c.title.clone(),
                year: c.year,
                publisher_or_place: c.edition_or_place.clone().unwrap_or_default(),
                source: c.source.label_pt().to_string(),
                url_or_path: c
                    .pdf_url
                    .clone()
                    .or_else(|| c.viewer_url.clone())
                    .unwrap_or_default(),
                language: c.language.clone().unwrap_or_default(),
                volume: c.division.format_code(),
                pages: c.page_count,
            })
            .collect();
        let (ext, content) = match fmt {
            "bib" => ("bib", export_bibtex(&recs)),
            "ris" => ("ris", export_ris(&recs)),
            "csv" => ("csv", export_csv(&recs)),
            _ => ("md", export_markdown(&recs)),
        };
        if let Some(path) = rfd::FileDialog::new()
            .set_file_name(format!("bibliotheca_catalogo.{ext}"))
            .save_file()
        {
            match std::fs::write(&path, content) {
                Ok(_) => {
                    self.status_line = format!(
                        "Exportados {} registro(s) para {}",
                        recs.len(),
                        path.display()
                    )
                }
                Err(e) => self.status_line = format!("Erro ao exportar: {e}"),
            }
        }
    }

    fn render_sidebar(&mut self, ui: &mut egui::Ui, pal: Palette) {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("BIBLIOTHECA")
                    .strong()
                    .size(14.0)
                    .color(pal.text_primary),
            );
            badge(
                ui,
                "PDF",
                pal.accent_primary,
                pal.accent_primary.gamma_multiply(0.16),
            );
        });
        ui.label(
            RichText::new("Curadoria filosófica · Rust")
                .size(11.0)
                .color(pal.text_muted),
        );
        ui.add_space(10.0);
        ui.separator();
        ui.add_space(6.0);

        let active_dl = self
            .downloads
            .values()
            .filter(|d| !d.done && !d.failed)
            .count();
        let nav_items: [(ActiveView, &str, Option<String>); 6] = [
            (ActiveView::Busca, "Busca nos Acervos", None),
            (
                ActiveView::Agente,
                "Agente IA (BYOK)",
                self.pending_approval.as_ref().map(|_| "!".into()),
            ),
            (
                ActiveView::Biblioteca,
                "Biblioteca Local",
                if self.library_items.is_empty() {
                    None
                } else {
                    Some(self.library_items.len().to_string())
                },
            ),
            (
                ActiveView::Downloads,
                "Downloads",
                if active_dl > 0 {
                    Some(active_dl.to_string())
                } else {
                    None
                },
            ),
            (ActiveView::Lacunas, "Lacunas (Gap Report)", None),
            (ActiveView::Configuracoes, "Configurações & APIs", None),
        ];

        for (view, label, pill) in nav_items {
            let selected = self.active_view == view;
            let fill = if selected {
                pal.bg_surface
            } else {
                egui::Color32::TRANSPARENT
            };
            let stroke = if selected {
                Stroke::new(1.0_f32, pal.border_strong)
            } else {
                Stroke::NONE
            };
            let resp = egui::Frame::none()
                .fill(fill)
                .stroke(stroke)
                .rounding(Rounding::same(4.0))
                .inner_margin(Margin::symmetric(10.0, 6.0))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let txt_color = if selected {
                            pal.accent_primary
                        } else {
                            pal.text_primary
                        };
                        ui.label(RichText::new(label).color(txt_color).size(12.5));
                        if let Some(p) = pill {
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    badge(ui, &p, pal.text_primary, pal.bg_hover);
                                },
                            );
                        }
                    });
                })
                .response
                .interact(egui::Sense::click());
            if resp.clicked() {
                self.active_view = view;
            }
        }

        ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
            ui.add_space(6.0);
            let theme_lbl = match self.config.theme {
                AppTheme::DarkZed => "Tema: Dark Grafite → Light",
                AppTheme::LightPapel => "Tema: Light Papel → Dark",
            };
            if ui.button(theme_lbl).clicked() {
                self.config.theme = match self.config.theme {
                    AppTheme::DarkZed => AppTheme::LightPapel,
                    AppTheme::LightPapel => AppTheme::DarkZed,
                };
                let _ = self.config.save();
            }
            ui.separator();
            ui.label(
                RichText::new(format!("{} autores no dicionário", self.onomastics.len()))
                    .size(11.0)
                    .color(pal.text_muted),
            );
        });
    }

    fn render_search_view(&mut self, ui: &mut egui::Ui, pal: Palette) {
        ui.heading("Busca Multi-Acervo (somente PDF)");
        ui.add_space(4.0);

        ui.horizontal(|ui| {
            let te = ui.add(
                egui::TextEdit::singleline(&mut self.query_input)
                    .hint_text("Ex.: Caetano, Francisco Zumel, Ficino De Religione, Proclo...")
                    .desired_width((ui.available_width() - 190.0).max(200.0)),
            );
            if te.changed() {
                self.refresh_expansion();
            }
            let enter = te.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if primary_button(
                ui,
                pal,
                if self.searching {
                    "Buscando..."
                } else {
                    "Buscar PDFs"
                },
            )
            .clicked()
                || enter
            {
                self.start_search();
            }
            if ui.button("Inspetor").clicked() {
                self.show_inspector = !self.show_inspector;
            }
        });

        // Chips editáveis de expansão onomástica
        if let Some(ref ex) = self.expanded {
            if ex.author_variants.len() > 1 || ex.canonical_author.is_some() {
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Expansão:").size(11.5).color(pal.text_muted));
                    if let Some(ref c) = ex.canonical_author {
                        badge(
                            ui,
                            c,
                            pal.accent_primary,
                            pal.accent_primary.gamma_multiply(0.14),
                        );
                    }
                    for v in ex.author_variants.iter().take(8) {
                        let enabled = !self.disabled_variants.contains(v);
                        if ui
                            .selectable_label(enabled, RichText::new(v).size(11.5))
                            .clicked()
                        {
                            if enabled {
                                self.disabled_variants.insert(v.clone());
                            } else {
                                self.disabled_variants.remove(v);
                            }
                        }
                    }
                });
            }
        }

        // Filtros compactos
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut self.filter_only_direct, "Somente download direto");
            ui.separator();
            ui.label(
                RichText::new("Idioma:")
                    .size(11.5)
                    .color(pal.text_secondary),
            );
            ui.add(
                egui::TextEdit::singleline(&mut self.filter_lang)
                    .hint_text("la/pt/en")
                    .desired_width(64.0),
            );
            ui.label(RichText::new("Ano:").size(11.5).color(pal.text_secondary));
            ui.add(
                egui::TextEdit::singleline(&mut self.filter_year_min)
                    .hint_text("min")
                    .desired_width(50.0),
            );
            ui.label("–");
            ui.add(
                egui::TextEdit::singleline(&mut self.filter_year_max)
                    .hint_text("máx")
                    .desired_width(50.0),
            );
        });

        ui.separator();

        // Barra de ações em lote
        if let Some(ref res) = self.search_result.clone() {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(format!("{} resultado(s)", res.candidates.len()))
                        .monospace()
                        .color(pal.text_secondary),
                );
                let sel_count = self.selected_candidates.len();
                if sel_count > 0
                    && primary_button(ui, pal, &format!("Baixar Selecionados ({sel_count})"))
                        .clicked()
                {
                    let to_dl: Vec<SearchCandidate> = res
                        .candidates
                        .iter()
                        .filter(|c| {
                            self.selected_candidates.contains(&c.source_id)
                                && c.download_mode == DownloadMode::DiretoLote
                        })
                        .cloned()
                        .collect();
                    for c in &to_dl {
                        self.enqueue_candidate_download(c);
                    }
                    self.active_view = ActiveView::Downloads;
                }
                if ui.button("Exportar .bib").clicked() {
                    self.export_candidates("bib");
                }
                if ui.button(".ris").clicked() {
                    self.export_candidates("ris");
                }
                if ui.button(".csv").clicked() {
                    self.export_candidates("csv");
                }
                if ui.button(".md").clicked() {
                    self.export_candidates("md");
                }
            });

            // Status das fontes
            ui.horizontal_wrapped(|ui| {
                for st in &res.source_statuses {
                    let fg = if st.ok { pal.status_ok } else { pal.text_muted };
                    badge(
                        ui,
                        &format!("{} ({})", st.source.short_code(), st.count),
                        fg,
                        pal.bg_surface,
                    );
                }
            });

            ui.add_space(4.0);

            egui::ScrollArea::vertical().show(ui, |ui| {
                for cand in &res.candidates {
                    let is_sel = self.selected_candidates.contains(&cand.source_id);
                    let is_active =
                        self.selected_candidate_id.as_deref() == Some(cand.source_id.as_str());
                    egui::Frame::none()
                        .fill(if is_active {
                            pal.bg_hover
                        } else {
                            pal.bg_panel
                        })
                        .stroke(Stroke::new(1.0_f32, pal.border_hairline))
                        .rounding(Rounding::same(4.0))
                        .inner_margin(Margin::symmetric(8.0, 6.0))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let mut chk = is_sel;
                                if cand.download_mode == DownloadMode::DiretoLote
                                    && ui.checkbox(&mut chk, "").changed()
                                {
                                    if chk {
                                        self.selected_candidates.insert(cand.source_id.clone());
                                    } else {
                                        self.selected_candidates.remove(&cand.source_id);
                                    }
                                }
                                let (m_fg, m_bg) = match cand.download_mode {
                                    DownloadMode::DiretoLote => {
                                        (pal.status_ok, pal.status_ok.gamma_multiply(0.14))
                                    }
                                    DownloadMode::AssistidoNavegador => {
                                        (pal.status_warn, pal.status_warn.gamma_multiply(0.14))
                                    }
                                    DownloadMode::ReferenciaCruzada => {
                                        (pal.accent_link, pal.accent_link.gamma_multiply(0.14))
                                    }
                                };
                                badge(ui, cand.download_mode.label_pt(), m_fg, m_bg);
                                badge(
                                    ui,
                                    cand.source.short_code(),
                                    pal.text_secondary,
                                    pal.bg_surface,
                                );

                                let yr = cand
                                    .year
                                    .map(|y| y.to_string())
                                    .unwrap_or_else(|| "s.d.".into());
                                let div = if cand.division.is_empty() {
                                    String::new()
                                } else {
                                    format!(" · {}", cand.division.format_code())
                                };
                                let line = format!(
                                    "{} — {} ({yr}{div})",
                                    cand.primary_author(),
                                    cand.title
                                );
                                if ui
                                    .link(RichText::new(line).color(pal.text_primary))
                                    .clicked()
                                {
                                    self.selected_candidate_id = Some(cand.source_id.clone());
                                }

                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if cand.download_mode == DownloadMode::DiretoLote
                                            && cand.pdf_url.is_some()
                                        {
                                            if ui.button("Baixar PDF").clicked() {
                                                self.enqueue_candidate_download(cand);
                                            }
                                        } else if let Some(ref vurl) = cand.viewer_url {
                                            ui.hyperlink_to("Abrir página", vurl);
                                        }
                                    },
                                );
                            });
                        });
                    ui.add_space(3.0);
                }
            });
        } else {
            ui.add_space(28.0);
            ui.label(
                RichText::new("Digite um autor ou obra acima. Exemplos: 'Caetano', 'Francisco Zumel', 'Marsilio Ficino', 'Proclo'.")
                    .color(pal.text_muted),
            );
        }
    }

    fn render_agent_view(&mut self, ui: &mut egui::Ui, pal: Palette) {
        ui.heading("Agente Bibliotecário (BYOK · Sandbox estilo Codex)");
        ui.horizontal_wrapped(|ui| {
            badge(
                ui,
                self.config.ai_provider.label_pt(),
                pal.accent_link,
                pal.accent_link.gamma_multiply(0.14),
            );
            ui.checkbox(
                &mut self.config.ai_auto_approve_in_library,
                "Auto-aprovar na pasta da biblioteca",
            );
            ui.checkbox(
                &mut self.config.ai_vision_enabled,
                "Visão de folha de rosto (hayro)",
            );
        });
        ui.separator();

        // Cartão de aprovação de 1 clique (estilo Codex)
        if let Some((approval, _)) = self.pending_approval.clone() {
            egui::Frame::none()
                .fill(pal.bg_surface)
                .stroke(Stroke::new(1.0_f32, pal.accent_primary))
                .rounding(Rounding::same(6.0))
                .inner_margin(Margin::same(12.0))
                .show(ui, |ui| {
                    ui.label(
                        RichText::new("APROVAÇÃO NECESSÁRIA (AÇÃO DE ESCRITA)")
                            .strong()
                            .color(pal.accent_primary)
                            .size(11.5),
                    );
                    ui.label(&approval.human_summary);
                    ui.label(
                        RichText::new(approval.tool_call.arguments.to_string())
                            .monospace()
                            .size(11.0)
                            .color(pal.text_secondary),
                    );
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if primary_button(ui, pal, "Aprovar e Executar").clicked() {
                            self.resolve_agent_approval(true);
                        }
                        if ui.button("Recusar").clicked() {
                            self.resolve_agent_approval(false);
                        }
                    });
                });
            ui.add_space(8.0);
        }

        egui::ScrollArea::vertical()
            .id_salt("agent_log_scroll")
            .max_height((ui.available_height() - 80.0).max(120.0))
            .show(ui, |ui| {
                for line in &self.agent_log {
                    let (prefix, color) = match line.kind {
                        "user" => ("VOCÊ", pal.accent_primary),
                        "assistant" => ("AGENTE", pal.text_primary),
                        "tool" => ("TOOL", pal.accent_link),
                        "tool_ok" => ("OK", pal.status_ok),
                        "err" => ("ERRO", pal.status_err),
                        _ => ("INFO", pal.text_muted),
                    };
                    egui::Frame::none()
                        .fill(if line.kind == "user" {
                            pal.bg_surface
                        } else {
                            pal.bg_panel
                        })
                        .stroke(Stroke::new(1.0_f32, pal.border_hairline))
                        .rounding(Rounding::same(4.0))
                        .inner_margin(Margin::symmetric(8.0, 5.0))
                        .show(ui, |ui| {
                            ui.label(RichText::new(prefix).monospace().size(10.5).color(color));
                            ui.label(RichText::new(&line.text).color(pal.text_primary));
                        });
                    ui.add_space(4.0);
                }
            });

        ui.separator();
        ui.horizontal(|ui| {
            let te = ui.add(
                egui::TextEdit::singleline(&mut self.agent_input)
                    .hint_text("Peça uma curadoria, busca multi-acervo ou plano de organização...")
                    .desired_width((ui.available_width() - 110.0).max(180.0)),
            );
            let enter = te.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if primary_button(
                ui,
                pal,
                if self.agent_running {
                    "Executando..."
                } else {
                    "Enviar"
                },
            )
            .clicked()
                || enter
            {
                let p = std::mem::take(&mut self.agent_input);
                self.send_agent_prompt(p);
            }
        });
    }

    fn render_library_view(&mut self, ui: &mut egui::Ui, pal: Palette) {
        ui.heading("Biblioteca Local & Organização Segura");
        ui.horizontal_wrapped(|ui| {
            if primary_button(
                ui,
                pal,
                if self.scanning_library {
                    "Auditando..."
                } else {
                    "Escanear Biblioteca"
                },
            )
            .clicked()
            {
                self.scan_library();
            }
            if ui.button("Planejar Organização (Dry-Run)").clicked() {
                let pdfs: Vec<PathBuf> = self
                    .library_items
                    .iter()
                    .map(|(p, _, _)| p.clone())
                    .collect();
                let plan = plan_organization(
                    &self.config.library_dir,
                    &pdfs,
                    &self.onomastics,
                    &self.taxonomy,
                );
                self.status_line = format!(
                    "Dry-Run: {} ação(ões) · {} conflito(s).",
                    plan.actionable_count, plan.conflicts_count
                );
                self.org_plan = Some(plan);
            }
            if let Some(ref plan) = self.org_plan.clone() {
                if plan.actionable_count > 0
                    && ui
                        .button(format!("Aplicar ({})", plan.actionable_count))
                        .clicked()
                {
                    if let Ok(db) = CatalogDb::open(&AppConfig::catalog_db_path()) {
                        match apply_organization_plan(plan, &db, "Organização via GUI") {
                            Ok(rep) => {
                                self.last_undo_batch = rep.batch_id;
                                self.status_line = format!(
                                    "Aplicado: {} movido(s), {} conflito(s) preservado(s).",
                                    rep.moved_count, rep.skipped_conflicts
                                );
                                self.org_plan = None;
                                self.scan_library();
                            }
                            Err(e) => self.status_line = format!("Erro: {e}"),
                        }
                    }
                }
            }
            if let Some(bid) = self.last_undo_batch {
                if ui.button(format!("Desfazer Lote #{bid}")).clicked() {
                    if let Ok(db) = CatalogDb::open(&AppConfig::catalog_db_path()) {
                        match undo_organization_batch(bid, &db) {
                            Ok(n) => {
                                self.status_line =
                                    format!("Lote #{bid} revertido ({n} arquivo(s)).");
                                self.last_undo_batch =
                                    db.latest_active_undo_batch_id().ok().flatten();
                                self.scan_library();
                            }
                            Err(e) => self.status_line = format!("Erro ao desfazer: {e}"),
                        }
                    }
                }
            }
        });

        ui.add(
            egui::TextEdit::singleline(&mut self.library_search)
                .hint_text("Filtrar PDFs catalogados...")
                .desired_width(320.0),
        );
        ui.separator();

        if let Some(ref plan) = self.org_plan {
            egui::Frame::none()
                .fill(pal.bg_surface)
                .stroke(Stroke::new(1.0_f32, pal.accent_primary))
                .rounding(Rounding::same(6.0))
                .inner_margin(Margin::same(10.0))
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(format!(
                            "Pré-visualização Dry-Run: {} mov., {} conflito(s)",
                            plan.actionable_count, plan.conflicts_count
                        ))
                        .strong()
                        .color(pal.accent_primary),
                    );
                    for op in plan
                        .operations
                        .iter()
                        .filter(|o| !o.already_organized)
                        .take(12)
                    {
                        ui.label(
                            RichText::new(format!(
                                "{}  →  {}",
                                op.src_path
                                    .file_name()
                                    .unwrap_or_default()
                                    .to_string_lossy(),
                                op.dst_path.display()
                            ))
                            .monospace()
                            .size(11.0),
                        );
                    }
                });
            ui.add_space(6.0);
        }

        let needle = self.library_search.trim().to_ascii_lowercase();
        let filtered: Vec<(PathBuf, PdfAuditReport, String)> = self
            .library_items
            .iter()
            .filter(|(p, _, s)| {
                needle.is_empty()
                    || p.to_string_lossy().to_ascii_lowercase().contains(&needle)
                    || s.to_ascii_lowercase().contains(&needle)
            })
            .cloned()
            .collect();

        egui::ScrollArea::vertical().show(ui, |ui| {
            for (path, audit, school) in filtered {
                egui::Frame::none()
                    .fill(pal.bg_panel)
                    .stroke(Stroke::new(1.0_f32, pal.border_hairline))
                    .rounding(Rounding::same(4.0))
                    .inner_margin(Margin::symmetric(8.0, 5.0))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let (fg, bg) = match audit.classification {
                                PdfClassification::IntegroComTexto => {
                                    (pal.status_ok, pal.status_ok.gamma_multiply(0.14))
                                }
                                PdfClassification::EscaneadoSemTexto => {
                                    (pal.status_warn, pal.status_warn.gamma_multiply(0.14))
                                }
                                PdfClassification::SuspeitoStub => {
                                    (pal.status_warn, pal.status_warn.gamma_multiply(0.14))
                                }
                                PdfClassification::Corrompido => {
                                    (pal.status_err, pal.status_err.gamma_multiply(0.14))
                                }
                            };
                            badge(ui, audit.classification.label_pt(), fg, bg);
                            badge(ui, &school, pal.text_secondary, pal.bg_surface);
                            let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("pdf");
                            if ui
                                .link(RichText::new(name).color(pal.text_primary))
                                .clicked()
                            {
                                self.open_in_inspector(&path);
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.label(
                                        RichText::new(format!(
                                            "{} p · {:.0} w/p",
                                            audit.page_count, audit.words_per_page
                                        ))
                                        .monospace()
                                        .size(11.0)
                                        .color(pal.text_muted),
                                    );
                                },
                            );
                        });
                    });
                ui.add_space(3.0);
            }
        });
    }

    fn render_downloads_view(&mut self, ui: &mut egui::Ui, pal: Palette) {
        ui.heading("Fila de Downloads Concorrente");
        ui.separator();
        if self.download_order.is_empty() {
            ui.label(RichText::new("Nenhum download na fila.").color(pal.text_muted));
            return;
        }
        let ids = self.download_order.clone();
        egui::ScrollArea::vertical().show(ui, |ui| {
            for id in ids {
                let mut open_path: Option<PathBuf> = None;
                if let Some(item) = self.downloads.get_mut(&id) {
                    egui::Frame::none()
                        .fill(pal.bg_panel)
                        .stroke(Stroke::new(1.0_f32, pal.border_hairline))
                        .rounding(Rounding::same(4.0))
                        .inner_margin(Margin::same(8.0))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(&item.label).strong());
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if item.done {
                                            if ui.button("Abrir no Inspetor").clicked() {
                                                open_path = Some(item.destination.clone());
                                            }
                                        } else if !item.failed && ui.button("Cancelar").clicked() {
                                            item.cancel.store(true, Ordering::Relaxed);
                                        }
                                    },
                                );
                            });
                            let progress = item
                                .total
                                .filter(|&t| t > 0)
                                .map(|t| (item.downloaded as f32 / t as f32).clamp(0.0, 1.0))
                                .unwrap_or(if item.done { 1.0 } else { 0.0 });
                            ui.add(egui::ProgressBar::new(progress).desired_height(6.0));
                            ui.label(
                                RichText::new(format!(
                                    "{} · {:.2} MB",
                                    item.status,
                                    item.downloaded as f64 / 1024.0 / 1024.0
                                ))
                                .monospace()
                                .size(11.0)
                                .color(pal.text_secondary),
                            );
                        });
                    ui.add_space(4.0);
                }
                if let Some(p) = open_path {
                    self.open_in_inspector(&p);
                }
            }
        });
    }

    fn render_gaps_view(&mut self, ui: &mut egui::Ui, pal: Palette) {
        ui.heading("Relatório de Lacunas (Gap Report)");
        ui.separator();
        let search_gaps = self
            .search_result
            .as_ref()
            .map(|r| r.gap_reports.as_slice())
            .unwrap_or(&[]);
        if search_gaps.is_empty() && self.local_gaps.is_empty() {
            ui.label(RichText::new("Nenhuma série multivolume com lacunas detectadas ainda. Execute uma busca ou escaneie a biblioteca.").color(pal.text_muted));
            return;
        }
        for (heading, list) in [
            ("Da última busca", search_gaps),
            ("Da biblioteca local", self.local_gaps.as_slice()),
        ] {
            if list.is_empty() {
                continue;
            }
            ui.label(RichText::new(heading).strong().color(pal.accent_primary));
            for g in list {
                egui::Frame::none()
                    .fill(pal.bg_panel)
                    .stroke(Stroke::new(1.0_f32, pal.border_hairline))
                    .rounding(Rounding::same(4.0))
                    .inner_margin(Margin::same(8.0))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(format!("{} — {}", g.author, g.work_title)).strong(),
                        );
                        ui.label(
                            RichText::new(format!(
                                "Presentes: {:?} | Faltantes: {:?} | Duplicados: {:?}",
                                g.present_numbers, g.missing_numbers, g.duplicate_numbers
                            ))
                            .monospace()
                            .size(11.5)
                            .color(pal.text_secondary),
                        );
                    });
                ui.add_space(4.0);
            }
        }
    }

    fn render_settings_view(&mut self, ui: &mut egui::Ui, pal: Palette) {
        ui.heading("Configurações & Cofre de APIs");
        ui.separator();
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.label(RichText::new("Biblioteca Local").strong());
            let mut dir_str = self.config.library_dir.to_string_lossy().into_owned();
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut dir_str).desired_width(360.0));
                if ui.button("Escolher pasta...").clicked() {
                    if let Some(chosen) = rfd::FileDialog::new().pick_folder() {
                        self.config.library_dir = chosen;
                        let _ = self.config.save();
                    }
                }
            });

            ui.add_space(8.0);
            ui.label(RichText::new("Provedor de IA Opcional (BYOK)").strong());
            ui.horizontal_wrapped(|ui| {
                for kind in [
                    AiProviderKind::GoogleAiStudio,
                    AiProviderKind::OpenAiCompat,
                    AiProviderKind::Anthropic,
                ] {
                    if ui
                        .selectable_label(self.config.ai_provider == kind, kind.label_pt())
                        .clicked()
                    {
                        self.config.ai_provider = kind;
                        self.config.ai_model = kind.default_model().to_string();
                        self.config.ai_base_url = kind.default_base_url().to_string();
                        let _ = self.config.save();
                    }
                }
            });
            ui.horizontal(|ui| {
                ui.label("Modelo:");
                ui.add(egui::TextEdit::singleline(&mut self.config.ai_model).desired_width(220.0));
                ui.label("Base URL:");
                ui.add(
                    egui::TextEdit::singleline(&mut self.config.ai_base_url).desired_width(280.0),
                );
            });

            ui.add_space(8.0);
            ui.label(
                RichText::new("Cofre Seguro de Chaves (Windows Credential Manager / Keyring)")
                    .strong(),
            );
            for (label, key_name) in [
                ("Google AI Studio (Gemini)", KEY_GOOGLE_AI_STUDIO),
                ("OpenAI-Compatível", KEY_OPENAI_COMPAT),
                ("Anthropic (Claude)", KEY_ANTHROPIC),
                ("Google Books API", KEY_GOOGLE_BOOKS),
                ("Europeana API", KEY_EUROPEANA),
                ("DPLA API", KEY_DPLA),
            ] {
                let present = self.secrets.has_key(key_name);
                ui.horizontal(|ui| {
                    ui.label(format!("{label:28}"));
                    badge(
                        ui,
                        if present {
                            "salva no cofre"
                        } else {
                            "não definida"
                        },
                        if present {
                            pal.status_ok
                        } else {
                            pal.text_muted
                        },
                        pal.bg_surface,
                    );
                    let entry = self.key_inputs.entry(key_name).or_default();
                    ui.add(
                        egui::TextEdit::singleline(entry)
                            .password(true)
                            .desired_width(190.0),
                    );
                    if ui.button("Salvar").clicked() && !entry.trim().is_empty() {
                        let _ = self.secrets.set(key_name, entry.trim());
                        entry.clear();
                    }
                    if present && ui.button("Remover").clicked() {
                        let _ = self.secrets.delete(key_name);
                    }
                });
            }

            if ui
                .button("Testar conexão do provedor de IA ativo")
                .clicked()
            {
                let cfg = self.config.clone();
                let key = self
                    .secrets
                    .get(cfg.ai_provider.secret_key_name())
                    .ok()
                    .flatten()
                    .unwrap_or_default();
                let tx = self.bg_tx.clone();
                self.api_test_status = Some("Testando conexão...".into());
                self.rt.spawn(async move {
                    use bibliotheca_agent::LlmProvider;
                    let cli = build_llm_client();
                    let name = cfg.ai_provider.label_pt().to_string();
                    let res = match cfg.ai_provider {
                        AiProviderKind::GoogleAiStudio => {
                            GeminiProvider::new(cli, &cfg.ai_base_url, &cfg.ai_model, key)
                                .ping()
                                .await
                                .map_err(|e| e.to_string())
                        }
                        AiProviderKind::OpenAiCompat => {
                            OpenAiCompatProvider::new(cli, &cfg.ai_base_url, &cfg.ai_model, key)
                                .ping()
                                .await
                                .map_err(|e| e.to_string())
                        }
                        AiProviderKind::Anthropic => {
                            AnthropicProvider::new(cli, &cfg.ai_base_url, &cfg.ai_model, key)
                                .ping()
                                .await
                                .map_err(|e| e.to_string())
                        }
                    };
                    let _ = tx.send(BgMessage::ApiTestResult(name, res));
                });
            }
            if let Some(ref st) = self.api_test_status {
                ui.label(RichText::new(st).monospace().size(11.5));
            }
            ui.add_space(10.0);
            if primary_button(ui, pal, "Salvar Preferências").clicked() {
                let _ = self.config.save();
                self.status_line = "Preferências salvas.".into();
            }
        });
    }

    fn render_inspector(&mut self, ui: &mut egui::Ui, pal: Palette) {
        ui.horizontal(|ui| {
            ui.heading("Inspetor & PDF Viewer");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("×").clicked() {
                    self.show_inspector = false;
                }
            });
        });
        ui.separator();

        if let Some(ref rep) = self.inspector_audit.clone() {
            ui.label(
                RichText::new(format!(
                    "{} págs · {:.1} pal./pág. · {}",
                    rep.page_count,
                    rep.words_per_page,
                    rep.classification.label_pt()
                ))
                .monospace()
                .size(11.5)
                .color(pal.text_secondary),
            );
            ui.label(
                RichText::new(format!(
                    "SHA-256: {}...",
                    &rep.sha256[..rep.sha256.len().min(20)]
                ))
                .monospace()
                .size(10.5)
                .color(pal.text_muted),
            );

            egui::CollapsingHeader::new("Editar Metadados Info")
                .default_open(false)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Título:");
                        ui.text_edit_singleline(&mut self.meta_title);
                    });
                    ui.horizontal(|ui| {
                        ui.label("Autor: ");
                        ui.text_edit_singleline(&mut self.meta_author);
                    });
                    ui.horizontal(|ui| {
                        ui.label("Tema:  ");
                        ui.text_edit_singleline(&mut self.meta_subject);
                    });
                    ui.horizontal(|ui| {
                        ui.label("Tags:  ");
                        ui.text_edit_singleline(&mut self.meta_keywords);
                    });
                    if primary_button(ui, pal, "Gravar Metadados").clicked() {
                        match write_pdf_metadata(
                            &rep.path,
                            &PdfMetadataPatch {
                                title: Some(self.meta_title.clone()),
                                author: Some(self.meta_author.clone()),
                                subject: Some(self.meta_subject.clone()),
                                keywords: Some(self.meta_keywords.clone()),
                                creator: Some("Bibliotheca".into()),
                            },
                        ) {
                            Ok(_) => self.status_line = "Metadados gravados com sucesso.".into(),
                            Err(e) => self.status_line = format!("Erro ao gravar metadados: {e}"),
                        }
                    }
                });
            ui.separator();
            if self.config.ai_vision_enabled {
                if let Some(active_path) = self.pdf_viewer.current_path().map(Path::to_path_buf) {
                    let cur_page = self.pdf_viewer.current_page();
                    if ui
                        .button(format!("Analisar pág. {cur_page} com IA (Visão)"))
                        .clicked()
                    {
                        let rel_or_abs = active_path
                            .strip_prefix(&self.config.library_dir)
                            .unwrap_or(&active_path)
                            .to_string_lossy()
                            .into_owned();
                        let prompt = format!(
                            "Inspecione visualmente a página {cur_page} de '{rel_or_abs}' e extraia autor real, título exato, tomo/volume, local/editora e ano."
                        );
                        self.active_view = ActiveView::Agente;
                        self.send_agent_prompt(prompt);
                    }
                }
            }
        }

        self.pdf_viewer.ui(ui, pal);
    }
}

impl eframe::App for BibliothecaApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.drain_bg(ctx);
        let pal = apply_theme(ctx, self.config.theme);

        // Barra de status inferior (24px)
        egui::TopBottomPanel::bottom("status_bar")
            .exact_height(24.0)
            .frame(
                egui::Frame::none()
                    .fill(pal.bg_base)
                    .stroke(Stroke::new(1.0_f32, pal.border_hairline))
                    .inner_margin(Margin::symmetric(10.0, 3.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(&self.status_line)
                            .size(11.5)
                            .color(pal.text_secondary),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            RichText::new(self.config.library_dir.to_string_lossy().as_ref())
                                .monospace()
                                .size(11.0)
                                .color(pal.text_muted),
                        );
                    });
                });
            });

        // Sidebar esquerda (216px)
        egui::SidePanel::left("sidebar")
            .resizable(false)
            .exact_width(216.0)
            .frame(
                egui::Frame::none()
                    .fill(pal.bg_panel)
                    .stroke(Stroke::new(1.0_f32, pal.border_hairline))
                    .inner_margin(Margin::same(10.0)),
            )
            .show(ctx, |ui| self.render_sidebar(ui, pal));

        // Inspetor + PDF Viewer à direita (380px-560px)
        if self.show_inspector {
            egui::SidePanel::right("inspector")
                .resizable(true)
                .default_width(410.0)
                .width_range(300.0..=640.0)
                .frame(
                    egui::Frame::none()
                        .fill(pal.bg_panel)
                        .stroke(Stroke::new(1.0_f32, pal.border_hairline))
                        .inner_margin(Margin::same(10.0)),
                )
                .show(ctx, |ui| self.render_inspector(ui, pal));
        }

        // Workspace central
        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(pal.bg_base)
                    .inner_margin(Margin::same(14.0)),
            )
            .show(ctx, |ui| match self.active_view {
                ActiveView::Busca => self.render_search_view(ui, pal),
                ActiveView::Agente => self.render_agent_view(ui, pal),
                ActiveView::Biblioteca => self.render_library_view(ui, pal),
                ActiveView::Downloads => self.render_downloads_view(ui, pal),
                ActiveView::Lacunas => self.render_gaps_view(ui, pal),
                ActiveView::Configuracoes => self.render_settings_view(ui, pal),
            });
    }
}

fn main() -> eframe::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_target(false)
        .init();

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("Falha ao inicializar runtime tokio");
    let handle = rt.handle().clone();

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Bibliotheca — Pesquisa & Curadoria Filosófica (PDF)")
            .with_inner_size([1340.0, 820.0])
            .with_min_inner_size([920.0, 560.0]),
        ..Default::default()
    };

    eframe::run_native(
        "Bibliotheca",
        options,
        Box::new(move |_cc| Ok(Box::new(BibliothecaApp::new(handle)))),
    )
}
