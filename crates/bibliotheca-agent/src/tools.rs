//! Catálogo fechado de ferramentas sandboxed do Agente IA (7 leitura + 4 escrita).
//! Não existe shell arbitrário nem ferramenta de exclusão de arquivos.

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use bibliotheca_core::catalog::CatalogDb;
use bibliotheca_core::onomastics::OnomasticsEngine;
use bibliotheca_core::organizer::{
    apply_organization_plan, plan_organization, undo_organization_batch, TaxonomyRules,
};
use bibliotheca_core::pdf_forensics::{audit_pdf, write_pdf_metadata, PdfMetadataPatch};
use bibliotheca_core::pdf_render::render_pages_as_png;
use bibliotheca_core::volumes::{analyze_series_gaps, SeriesEntry};
use bibliotheca_sources::{
    search_all_smart, BatchDownloader, DownloadTask, SearchOptions, SourceKind,
};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use crate::providers::{ImageAttachment, ToolSpec};
use crate::sandbox::SandboxGuard;

/// Ferramentas classificadas como leitura (autônomas) ou escrita (exigem aprovação ou toggle).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolAccess {
    ReadOnly,
    WriteRequiresApproval,
}

/// Retorna a especificação completa de todas as ferramentas expostas ao modelo.
pub fn tool_specs(vision_enabled: bool) -> Vec<ToolSpec> {
    let mut tools = vec![
        ToolSpec {
            name: "expandir_autor_filosofico".into(),
            description: "Expande o nome de um autor filosófico em suas variações vernáculas, latinas, genitivas e obras principais.".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "consulta": { "type": "string", "description": "Nome do autor ou autor + obra (ex.: 'Caetano De Ente')." }
                },
                "required": ["consulta"]
            }),
        },
        ToolSpec {
            name: "buscar_acervos_pdf".into(),
            description: "Busca PDFs de domínio público em paralelo em 14 fontes (ia, gallica, mdz, erara, gbooks, openlibrary, prdl, hathitrust, hal, openalex, zenodo, wikisource, europeana, dpla).".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "consulta": { "type": "string", "description": "Termo de busca (ou autor)." },
                    "fontes": { "type": "array", "items": { "type": "string" }, "description": "Opcional: ia, gallica, mdz, erara, gbooks, openlibrary, prdl, hathitrust, hal, openalex, zenodo, wikisource, europeana, dpla." },
                    "limite": { "type": "integer", "description": "Resultados por fonte (padrão: 10)." },
                    "somente_direto": { "type": "boolean", "description": "Retornar apenas PDFs com download direto em lote." },
                    "idioma": { "type": "string", "description": "Filtro opcional de idioma ISO (ex.: la, pt, en, fr, de)." },
                    "ano_min": { "type": "integer", "description": "Ano mínimo de publicação." },
                    "ano_max": { "type": "integer", "description": "Ano máximo de publicação." }
                },
                "required": ["consulta"]
            }),
        },
        ToolSpec {
            name: "listar_pdfs_biblioteca".into(),
            description: "Lista todos os arquivos PDF existentes na pasta da biblioteca (sandbox), com caminho relativo e tamanho em bytes.".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "limite": { "type": "integer", "description": "Máximo de arquivos retornados (padrão: 100)." }
                }
            }),
        },
        ToolSpec {
            name: "analisar_lacunas_serie".into(),
            description: "Agrupa entradas multivolume e identifica tomos/volumes presentes, faltantes e duplicados.".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "entradas": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "serie": { "type": "string" },
                                "autor": { "type": "string" },
                                "titulo": { "type": "string" },
                                "tomo": { "type": "integer" }
                            },
                            "required": ["serie", "autor", "titulo", "tomo"]
                        }
                    }
                },
                "required": ["entradas"]
            }),
        },
        ToolSpec {
            name: "inspecionar_pdf_local".into(),
            description: "Audita um PDF dentro da pasta da biblioteca: páginas, palavras/página, SHA-256, integridade e metadados.".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "caminho": { "type": "string", "description": "Caminho relativo à pasta da biblioteca (ou absoluto dentro dela)." }
                },
                "required": ["caminho"]
            }),
        },
        ToolSpec {
            name: "consultar_catalogo_local".into(),
            description: "Pesquisa no catálogo local (redb) os PDFs já catalogados na biblioteca do usuário.".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "consulta": { "type": "string" },
                    "limite": { "type": "integer" }
                },
                "required": ["consulta"]
            }),
        },
        ToolSpec {
            name: "planejar_organizacao_dry_run".into(),
            description: "Gera pré-visualização (Dry-Run) de renomeação e roteamento taxonômico sem alterar nenhum arquivo no disco.".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "caminhos": { "type": "array", "items": { "type": "string" }, "description": "Opcional: lista de PDFs relativos à biblioteca. Se vazio, varre a biblioteca inteira." }
                }
            }),
        },
        ToolSpec {
            name: "enfileirar_downloads_pdf".into(),
            description: "[ESCRITA] Baixa uma lista de PDFs diretos para a pasta da biblioteca (validação forense automática pós-download).".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "itens": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "url": { "type": "string" },
                                "nome_destino": { "type": "string", "description": "Caminho relativo dentro da biblioteca, terminando em .pdf" },
                                "rotulo": { "type": "string" }
                            },
                            "required": ["url", "nome_destino"]
                        }
                    }
                },
                "required": ["itens"]
            }),
        },
        ToolSpec {
            name: "editar_metadados_pdf".into(),
            description: "[ESCRITA] Atualiza atomicamente os metadados Info (Title, Author, Subject, Keywords) de um PDF na biblioteca.".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "caminho": { "type": "string" },
                    "titulo": { "type": "string" },
                    "autor": { "type": "string" },
                    "assunto": { "type": "string" },
                    "palavras_chave": { "type": "string" }
                },
                "required": ["caminho"]
            }),
        },
        ToolSpec {
            name: "aplicar_organizacao_renomeacao".into(),
            description: "[ESCRITA] Executa a organização e renomeação dos PDFs na biblioteca (sem sobrescrever conflitos e com Undo salvo).".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "descricao": { "type": "string" },
                    "caminhos": { "type": "array", "items": { "type": "string" } }
                }
            }),
        },
        ToolSpec {
            name: "desfazer_ultimo_lote".into(),
            description: "[ESCRITA] Reverte o último lote de organização/renomeação registrado no catálogo local.".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "lote_id": { "type": "integer", "description": "Opcional: ID específico do lote." }
                }
            }),
        },
    ];

    if vision_enabled {
        tools.push(ToolSpec {
            name: "inspecionar_folha_de_rosto_visual".into(),
            description: "Renderiza até 4 páginas-chave (ex.: [1, 2, 5, 7]) de um PDF local via hayro em memória para conferência visual de folha de rosto.".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "caminho": { "type": "string" },
                    "paginas": { "type": "array", "items": { "type": "integer" }, "description": "Até 4 números de página (1-indexed)." }
                },
                "required": ["caminho"]
            }),
        });
    }

    tools
}

pub fn classify_tool(name: &str) -> ToolAccess {
    match name {
        "enfileirar_downloads_pdf"
        | "editar_metadados_pdf"
        | "aplicar_organizacao_renomeacao"
        | "desfazer_ultimo_lote" => ToolAccess::WriteRequiresApproval,
        _ => ToolAccess::ReadOnly,
    }
}

/// Contexto operacional seguro passado às ferramentas do agente.
pub struct ToolContext {
    pub sandbox: SandboxGuard,
    pub onomastics: OnomasticsEngine,
    pub taxonomy: TaxonomyRules,
    pub http_client: Client,
    pub downloader: BatchDownloader,
    pub catalog_db_path: PathBuf,
    pub vision_enabled: bool,
    pub search_options: SearchOptions,
}

/// Saída estruturada de uma execução de ferramenta.
pub struct ToolOutput {
    pub json_text: String,
    pub images: Vec<ImageAttachment>,
    pub summary: String,
}

impl ToolContext {
    pub fn open_catalog(&self) -> Result<CatalogDb, String> {
        CatalogDb::open(&self.catalog_db_path).map_err(|e| e.to_string())
    }

    fn collect_pdfs_in_library(&self, paths_opt: Option<&[Value]>) -> Result<Vec<PathBuf>, String> {
        if let Some(arr) = paths_opt.filter(|a| !a.is_empty()) {
            let mut out = Vec::new();
            for v in arr {
                if let Some(s) = v.as_str() {
                    let resolved = self.sandbox.resolve_inside(s).map_err(|e| e.to_string())?;
                    if resolved.is_file() {
                        out.push(resolved);
                    }
                }
            }
            return Ok(out);
        }
        let mut found = Vec::new();
        scan_pdfs(self.sandbox.root(), &mut found, 6);
        Ok(found)
    }

    /// Executa uma ferramenta específica dentro da sandbox.
    pub async fn execute(&self, name: &str, args: &Value) -> ToolOutput {
        match name {
            "expandir_autor_filosofico" => {
                let q = args.get("consulta").and_then(Value::as_str).unwrap_or("");
                let ex = self.onomastics.expand_query(q);
                let txt = serde_json::to_string_pretty(&ex).unwrap_or_default();
                ToolOutput {
                    summary: format!(
                        "Expansão de '{}': {} variante(s)",
                        q,
                        ex.author_variants.len()
                    ),
                    json_text: txt,
                    images: Vec::new(),
                }
            }
            "listar_pdfs_biblioteca" => {
                let lim = args.get("limite").and_then(Value::as_u64).unwrap_or(100) as usize;
                let mut pdfs = Vec::new();
                scan_pdfs(self.sandbox.root(), &mut pdfs, 6);
                pdfs.sort();
                let total = pdfs.len();
                let items: Vec<Value> = pdfs
                    .into_iter()
                    .take(lim.clamp(1, 500))
                    .map(|p| {
                        let rel = p
                            .strip_prefix(self.sandbox.root())
                            .unwrap_or(&p)
                            .to_string_lossy()
                            .replace('\\', "/");
                        let size = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
                        json!({ "caminho_relativo": rel, "tamanho_bytes": size })
                    })
                    .collect();
                let payload = json!({ "total_pdfs": total, "arquivos": items });
                ToolOutput {
                    summary: format!("Biblioteca local: {total} PDF(s) encontrados."),
                    json_text: serde_json::to_string_pretty(&payload).unwrap_or_default(),
                    images: Vec::new(),
                }
            }
            "buscar_acervos_pdf" => {
                let q = args.get("consulta").and_then(Value::as_str).unwrap_or("");
                let ex = self.onomastics.expand_query(q);
                let mut opts = self.search_options.clone();
                if let Some(lim) = args.get("limite").and_then(Value::as_u64) {
                    opts.limit_per_source = (lim as usize).clamp(1, 30);
                }
                if let Some(only_d) = args.get("somente_direto").and_then(Value::as_bool) {
                    opts.only_direct_pdf = only_d;
                }
                if let Some(lang) = args.get("idioma").and_then(Value::as_str) {
                    if !lang.trim().is_empty() {
                        opts.language_filter = Some(lang.trim().to_string());
                    }
                }
                if let Some(ymin) = args.get("ano_min").and_then(Value::as_u64) {
                    opts.year_min = u16::try_from(ymin).ok();
                }
                if let Some(ymax) = args.get("ano_max").and_then(Value::as_u64) {
                    opts.year_max = u16::try_from(ymax).ok();
                }
                if let Some(arr) = args.get("fontes").and_then(Value::as_array) {
                    let picked: Vec<SourceKind> = arr
                        .iter()
                        .filter_map(Value::as_str)
                        .filter_map(SourceKind::from_code)
                        .collect();
                    if !picked.is_empty() {
                        opts.sources = picked;
                    }
                }
                let res = search_all_smart(&self.http_client, &ex, &opts).await;
                let preview: Vec<Value> = res
                    .candidates
                    .iter()
                    .take(25)
                    .map(|c| {
                        json!({
                            "source": c.source.short_code(),
                            "source_id": c.source_id,
                            "title": c.title,
                            "authors": c.authors,
                            "year": c.year,
                            "edition_or_place": c.edition_or_place,
                            "language": c.language,
                            "page_count": c.page_count,
                            "volume": c.division.format_code(),
                            "confidence_score": c.confidence_score,
                            "download_mode": c.download_mode.label_pt(),
                            "pdf_url": c.pdf_url,
                            "viewer_url": c.viewer_url,
                            "alternate_links": c.alternate_links,
                        })
                    })
                    .collect();
                let payload = json!({
                    "consulta": res.query,
                    "autor_canonico": ex.canonical_author,
                    "consultas_executadas": res.executed_queries,
                    "total_encontrado": res.candidates.len(),
                    "resultados_principais": preview,
                    "lacunas": res.gap_reports,
                    "status_fontes": res.source_statuses,
                });
                ToolOutput {
                    summary: format!(
                        "Busca '{}': {} PDFs/referências ({} série(s) com lacuna)",
                        q,
                        res.candidates.len(),
                        res.gap_reports.len()
                    ),
                    json_text: serde_json::to_string_pretty(&payload).unwrap_or_default(),
                    images: Vec::new(),
                }
            }
            "analisar_lacunas_serie" => {
                let mut entries = Vec::new();
                if let Some(arr) = args.get("entradas").and_then(Value::as_array) {
                    for e in arr {
                        let tomo = e.get("tomo").and_then(Value::as_u64).unwrap_or(0) as u32;
                        if tomo == 0 {
                            continue;
                        }
                        entries.push(SeriesEntry {
                            series_key: e
                                .get("serie")
                                .and_then(Value::as_str)
                                .unwrap_or("serie")
                                .into(),
                            author: e.get("autor").and_then(Value::as_str).unwrap_or("").into(),
                            work_title: e
                                .get("titulo")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .into(),
                            division: bibliotheca_core::VolumeDivision {
                                tomus: Some(tomo),
                                ..Default::default()
                            },
                            label: format!("T{tomo:02}"),
                        });
                    }
                }
                let reps = analyze_series_gaps(&entries);
                ToolOutput {
                    summary: format!("Gap Report gerado para {} série(s).", reps.len()),
                    json_text: serde_json::to_string_pretty(&reps).unwrap_or_default(),
                    images: Vec::new(),
                }
            }
            "inspecionar_pdf_local" => {
                let raw = args.get("caminho").and_then(Value::as_str).unwrap_or("");
                match self.sandbox.resolve_inside(raw) {
                    Ok(path) => match audit_pdf(&path) {
                        Ok(rep) => ToolOutput {
                            summary: format!(
                                "Inspecionado '{}' — {} págs, {:.1} w/p ({})",
                                path.file_name().and_then(|s| s.to_str()).unwrap_or("pdf"),
                                rep.page_count,
                                rep.words_per_page,
                                rep.classification.label_pt()
                            ),
                            json_text: serde_json::to_string_pretty(&rep).unwrap_or_default(),
                            images: Vec::new(),
                        },
                        Err(e) => ToolOutput {
                            summary: format!("Falha ao auditar PDF: {e}"),
                            json_text: json!({ "erro": e.to_string() }).to_string(),
                            images: Vec::new(),
                        },
                    },
                    Err(e) => ToolOutput {
                        summary: e.to_string(),
                        json_text: json!({ "erro": e.to_string() }).to_string(),
                        images: Vec::new(),
                    },
                }
            }
            "inspecionar_folha_de_rosto_visual" => {
                if !self.vision_enabled {
                    return ToolOutput {
                        summary: "Inspeção visual desabilitada nas configurações.".into(),
                        json_text: json!({ "erro": "Ative a opção 'Visão de folha de rosto' nas Configurações." }).to_string(),
                        images: Vec::new(),
                    };
                }
                let raw = args.get("caminho").and_then(Value::as_str).unwrap_or("");
                let pages: Vec<usize> = args
                    .get("paginas")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_u64)
                            .map(|n| n.max(1) as usize)
                            .take(4)
                            .collect()
                    })
                    .filter(|v: &Vec<usize>| !v.is_empty())
                    .unwrap_or_else(|| vec![1, 2, 5, 7]);

                match self.sandbox.resolve_inside(raw) {
                    Ok(path) => match render_pages_as_png(&path, &pages, 1.1) {
                        Ok(imgs) => {
                            let attachments: Vec<ImageAttachment> = imgs
                                .into_iter()
                                .map(|(pnum, png_bytes)| ImageAttachment {
                                    mime_type: "image/png".into(),
                                    base64_data: BASE64.encode(png_bytes),
                                    label: format!("Página {pnum}"),
                                })
                                .collect();
                            ToolOutput {
                                summary: format!(
                                    "Renderizadas {} página(s) para análise visual.",
                                    attachments.len()
                                ),
                                json_text: json!({ "paginas_renderizadas": pages, "arquivo": raw })
                                    .to_string(),
                                images: attachments,
                            }
                        }
                        Err(e) => ToolOutput {
                            summary: format!("Falha ao renderizar páginas: {e}"),
                            json_text: json!({ "erro": e.to_string() }).to_string(),
                            images: Vec::new(),
                        },
                    },
                    Err(e) => ToolOutput {
                        summary: e.to_string(),
                        json_text: json!({ "erro": e.to_string() }).to_string(),
                        images: Vec::new(),
                    },
                }
            }
            "consultar_catalogo_local" => {
                let q = args.get("consulta").and_then(Value::as_str).unwrap_or("");
                let lim = args.get("limite").and_then(Value::as_u64).unwrap_or(20) as usize;
                match self
                    .open_catalog()
                    .and_then(|db| db.search_fts(q, lim).map_err(|e| e.to_string()))
                {
                    Ok(rows) => ToolOutput {
                        summary: format!(
                            "Catálogo local: {} resultado(s) para '{}'.",
                            rows.len(),
                            q
                        ),
                        json_text: serde_json::to_string_pretty(&rows).unwrap_or_default(),
                        images: Vec::new(),
                    },
                    Err(e) => ToolOutput {
                        summary: format!("Erro no catálogo: {e}"),
                        json_text: json!({ "erro": e }).to_string(),
                        images: Vec::new(),
                    },
                }
            }
            "planejar_organizacao_dry_run" => {
                let paths = args
                    .get("caminhos")
                    .and_then(Value::as_array)
                    .map(Vec::as_slice);
                match self.collect_pdfs_in_library(paths) {
                    Ok(pdfs) => {
                        let plan = plan_organization(
                            self.sandbox.root(),
                            &pdfs,
                            &self.onomastics,
                            &self.taxonomy,
                        );
                        ToolOutput {
                            summary: format!(
                                "Dry-Run: {} operação(ões) planejada(s), {} conflito(s).",
                                plan.actionable_count, plan.conflicts_count
                            ),
                            json_text: serde_json::to_string_pretty(&plan).unwrap_or_default(),
                            images: Vec::new(),
                        }
                    }
                    Err(e) => ToolOutput {
                        summary: e.clone(),
                        json_text: json!({ "erro": e }).to_string(),
                        images: Vec::new(),
                    },
                }
            }
            "enfileirar_downloads_pdf" => {
                let items = args
                    .get("itens")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let mut report = Vec::new();
                for item in items {
                    let url = item.get("url").and_then(Value::as_str).unwrap_or("");
                    let dest_rel = item
                        .get("nome_destino")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let label = item
                        .get("rotulo")
                        .and_then(Value::as_str)
                        .unwrap_or(dest_rel);
                    if !bibliotheca_sources::sources::is_safe_public_http_url(url) {
                        report.push(json!({
                            "url": url,
                            "ok": false,
                            "erro": "URL bloqueada: apenas URLs públicas HTTP(S) são permitidas."
                        }));
                        continue;
                    }
                    match self.sandbox.resolve_inside(dest_rel) {
                        Ok(dst) => {
                            let is_pdf = dst
                                .extension()
                                .and_then(|e| e.to_str())
                                .is_some_and(|e| e.eq_ignore_ascii_case("pdf"));
                            if !is_pdf {
                                report.push(json!({
                                    "url": url,
                                    "ok": false,
                                    "erro": "Destino recusado: o arquivo deve terminar em .pdf."
                                }));
                                continue;
                            }
                            let task = DownloadTask {
                                id: uuid::Uuid::new_v4().to_string(),
                                label: label.to_string(),
                                url: url.to_string(),
                                destination: dst.clone(),
                                cancel: Arc::new(AtomicBool::new(false)),
                            };
                            match self.downloader.download_one(task, None).await {
                                Ok(audit) => {
                                    if let Ok(db) = self.open_catalog() {
                                        let _ = db.upsert_local_file(
                                            &audit,
                                            "",
                                            label,
                                            "",
                                            "Agente IA",
                                            None,
                                            "",
                                        );
                                    }
                                    report.push(json!({
                                        "ok": true,
                                        "arquivo": dst,
                                        "paginas": audit.page_count,
                                        "classificacao": audit.classification.label_pt(),
                                    }));
                                }
                                Err(e) => {
                                    report.push(
                                        json!({ "ok": false, "url": url, "erro": e.to_string() }),
                                    );
                                }
                            }
                        }
                        Err(e) => {
                            report.push(json!({ "ok": false, "url": url, "erro": e.to_string() }));
                        }
                    }
                }
                let ok_count = report
                    .iter()
                    .filter(|r| r.get("ok").and_then(Value::as_bool) == Some(true))
                    .count();
                let err_count = report.len().saturating_sub(ok_count);
                let first_err = report
                    .iter()
                    .find(|r| r.get("ok").and_then(Value::as_bool) == Some(false))
                    .and_then(|r| r.get("erro").and_then(Value::as_str))
                    .map(|s| format!(" ({s})"))
                    .unwrap_or_default();
                ToolOutput {
                    summary: format!(
                        "Downloads: {ok_count} baixado(s), {err_count} falha(s){first_err}."
                    ),
                    json_text: serde_json::to_string_pretty(&report).unwrap_or_default(),
                    images: Vec::new(),
                }
            }
            "editar_metadados_pdf" => {
                let raw = args.get("caminho").and_then(Value::as_str).unwrap_or("");
                match self.sandbox.resolve_inside(raw) {
                    Ok(path) => {
                        let patch = PdfMetadataPatch {
                            title: args
                                .get("titulo")
                                .and_then(Value::as_str)
                                .map(ToOwned::to_owned),
                            author: args
                                .get("autor")
                                .and_then(Value::as_str)
                                .map(ToOwned::to_owned),
                            subject: args
                                .get("assunto")
                                .and_then(Value::as_str)
                                .map(ToOwned::to_owned),
                            keywords: args
                                .get("palavras_chave")
                                .and_then(Value::as_str)
                                .map(ToOwned::to_owned),
                            creator: Some("Bibliotheca".into()),
                        };
                        match write_pdf_metadata(&path, &patch) {
                            Ok(meta) => ToolOutput {
                                summary: format!(
                                    "Metadados atualizados em '{}'.",
                                    path.file_name().and_then(|s| s.to_str()).unwrap_or("pdf")
                                ),
                                json_text: serde_json::to_string_pretty(&meta).unwrap_or_default(),
                                images: Vec::new(),
                            },
                            Err(e) => ToolOutput {
                                summary: format!("Falha ao gravar metadados: {e}"),
                                json_text: json!({ "erro": e.to_string() }).to_string(),
                                images: Vec::new(),
                            },
                        }
                    }
                    Err(e) => ToolOutput {
                        summary: e.to_string(),
                        json_text: json!({ "erro": e.to_string() }).to_string(),
                        images: Vec::new(),
                    },
                }
            }
            "aplicar_organizacao_renomeacao" => {
                let desc = args
                    .get("descricao")
                    .and_then(Value::as_str)
                    .unwrap_or("Organização executada pelo Agente IA");
                let paths = args
                    .get("caminhos")
                    .and_then(Value::as_array)
                    .map(Vec::as_slice);
                match self.collect_pdfs_in_library(paths).and_then(|pdfs| {
                    let db = self.open_catalog()?;
                    let plan = plan_organization(self.sandbox.root(), &pdfs, &self.onomastics, &self.taxonomy);
                    apply_organization_plan(&plan, &db, desc).map_err(|e| e.to_string())
                }) {
                    Ok(rep) => ToolOutput {
                        summary: format!(
                            "Organização aplicada: {} arquivo(s) movido(s), {} conflito(s) ignorado(s).",
                            rep.moved_count, rep.skipped_conflicts
                        ),
                        json_text: serde_json::to_string_pretty(&rep).unwrap_or_default(),
                        images: Vec::new(),
                    },
                    Err(e) => ToolOutput {
                        summary: format!("Erro na organização: {e}"),
                        json_text: json!({ "erro": e }).to_string(),
                        images: Vec::new(),
                    },
                }
            }
            "desfazer_ultimo_lote" => {
                let explicit_id = args.get("lote_id").and_then(Value::as_i64);
                let res = self.open_catalog().and_then(|db| {
                    let id = match explicit_id {
                        Some(x) => Some(x),
                        None => db
                            .latest_active_undo_batch_id()
                            .map_err(|e| e.to_string())?,
                    };
                    match id {
                        Some(bid) => undo_organization_batch(bid, &db)
                            .map(|n| (bid, n))
                            .map_err(|e| e.to_string()),
                        None => Err("Nenhum lote ativo para desfazer.".into()),
                    }
                });
                match res {
                    Ok((bid, n)) => ToolOutput {
                        summary: format!("Lote #{bid} desfeito ({n} arquivo(s) restaurado(s))."),
                        json_text: json!({ "lote_id": bid, "restaurados": n }).to_string(),
                        images: Vec::new(),
                    },
                    Err(e) => ToolOutput {
                        summary: e.clone(),
                        json_text: json!({ "erro": e }).to_string(),
                        images: Vec::new(),
                    },
                }
            }
            _ => ToolOutput {
                summary: format!("Ferramenta desconhecida: {name}"),
                json_text: json!({ "erro": format!("Ferramenta não permitida: {name}") })
                    .to_string(),
                images: Vec::new(),
            },
        }
    }
}

fn scan_pdfs(dir: &Path, out: &mut Vec<PathBuf>, depth: usize) {
    if depth == 0 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            scan_pdfs(&path, out, depth - 1);
        } else if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
        {
            out.push(path);
        }
    }
}
