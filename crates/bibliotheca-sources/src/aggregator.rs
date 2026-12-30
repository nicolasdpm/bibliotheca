//! Motor agregador paralelo: busca em múltiplos repositórios, deduplica, ranqueia e gera Gap Report.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use bibliotheca_core::onomastics::normalize_text;
use bibliotheca_core::volumes::{analyze_series_gaps, SeriesEntry};
use reqwest::Client;
use tokio::task::JoinSet;

use crate::models::{
    AggregatedSearchResult, DownloadMode, SearchCandidate, SearchOptions, SourceError, SourceKind,
    SourceStatus,
};
use crate::sources;

/// Constrói um cliente HTTP padrão educado (User-Agent claro + timeout).
pub fn build_http_client(timeout_secs: u64) -> Client {
    Client::builder()
        .user_agent("Bibliotheca/0.1 (Pesquisa Bibliografica Academica; PDF-only)")
        .timeout(Duration::from_secs(timeout_secs))
        .build()
        .expect("Falha ao inicializar cliente HTTP TLS")
}

/// Executa busca paralela em todas as fontes habilitadas para uma lista de consultas expandidas.
pub async fn search_all(
    client: &Client,
    original_query: &str,
    expanded_queries: &[String],
    options: &SearchOptions,
) -> AggregatedSearchResult {
    let queries_to_run: Vec<String> = if expanded_queries.is_empty() {
        vec![original_query.trim().to_string()]
    } else {
        expanded_queries.iter().take(4).cloned().collect()
    };

    let mut join_set = JoinSet::new();

    for source in &options.sources {
        let src = *source;
        let cli = client.clone();
        let limit = options.limit_per_source;
        let qlist = queries_to_run.clone();
        let gb_key = options.google_books_api_key.clone();
        let eu_key = options.europeana_api_key.clone();
        let dpla_key = options.dpla_api_key.clone();

        join_set.spawn(async move {
            let mut collected = Vec::new();
            let mut last_err: Option<String> = None;

            for q in &qlist {
                let res = match src {
                    SourceKind::InternetArchive => {
                        sources::internet_archive::search(&cli, q, limit).await
                    }
                    SourceKind::Gallica => sources::gallica::search(&cli, q, limit).await,
                    SourceKind::Mdz => sources::mdz::search(&cli, q, limit).await,
                    SourceKind::GoogleBooks => {
                        sources::google_books::search(&cli, q, limit, gb_key.as_deref()).await
                    }
                    SourceKind::OpenLibrary => {
                        sources::crossref::search_open_library(&cli, q, limit).await
                    }
                    SourceKind::Prdl => sources::crossref::search_prdl(&cli, q, limit).await,
                    SourceKind::HathiTrust => {
                        sources::crossref::search_hathitrust(&cli, q, limit).await
                    }
                    SourceKind::Europeana => {
                        sources::heritage::search_europeana(&cli, q, limit, eu_key.as_deref()).await
                    }
                    SourceKind::Dpla => {
                        sources::heritage::search_dpla(&cli, q, limit, dpla_key.as_deref()).await
                    }
                };

                match res {
                    Ok(mut items) => {
                        collected.append(&mut items);
                        // Fontes de referência cruzada precisam apenas da 1ª consulta
                        if matches!(src, SourceKind::Prdl | SourceKind::HathiTrust) {
                            break;
                        }
                    }
                    Err(SourceError::MissingApiKey(name)) => {
                        return (
                            SourceStatus {
                                source: src,
                                ok: false,
                                count: 0,
                                message: Some(format!("Chave de API não configurada para {name}.")),
                            },
                            Vec::new(),
                        );
                    }
                    Err(e) => {
                        last_err = Some(e.to_string());
                    }
                }
            }

            let status = if collected.is_empty() && last_err.is_some() {
                SourceStatus {
                    source: src,
                    ok: false,
                    count: 0,
                    message: last_err,
                }
            } else {
                SourceStatus {
                    source: src,
                    ok: true,
                    count: collected.len(),
                    message: last_err,
                }
            };
            (status, collected)
        });
    }

    let mut all_candidates = Vec::new();
    let mut statuses = Vec::new();
    while let Some(joined) = join_set.join_next().await {
        if let Ok((st, mut items)) = joined {
            statuses.push(st);
            all_candidates.append(&mut items);
        }
    }
    statuses.sort_by_key(|s| s.source.short_code());

    // Filtros solicitados pelo usuário
    let lang_filter = options
        .language_filter
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase);

    all_candidates.retain(|c| {
        if options.only_direct_pdf && c.download_mode != DownloadMode::DiretoLote {
            return false;
        }
        if let Some(ymin) = options.year_min {
            if c.year.is_some_and(|y| y < ymin) {
                return false;
            }
        }
        if let Some(ymax) = options.year_max {
            if c.year.is_some_and(|y| y > ymax) {
                return false;
            }
        }
        if let Some(ref lf) = lang_filter {
            if let Some(ref cl) = c.language {
                if !cl.to_ascii_lowercase().starts_with(lf.as_str()) {
                    return false;
                }
            } else {
                return false;
            }
        }
        true
    });

    // Deduplicação inteligente mantendo o melhor modo de download e preservando links alternativos
    let deduped = deduplicate_and_rank(all_candidates);

    // Gap Report automático para séries multivolume detectadas
    let series_entries: Vec<SeriesEntry> = deduped
        .iter()
        .filter(|c| c.division.primary_number().is_some())
        .map(|c| {
            let base_title = strip_volume_suffix(&c.title);
            let series_key = format!(
                "{}::{}",
                normalize_text(c.primary_author()),
                normalize_text(&base_title)
            );
            SeriesEntry {
                series_key,
                author: c.primary_author().to_string(),
                work_title: base_title,
                division: c.division.clone(),
                label: format!("{} ({})", c.title, c.source.label_pt()),
            }
        })
        .collect();
    let gap_reports = analyze_series_gaps(&series_entries);

    AggregatedSearchResult {
        query: original_query.to_string(),
        executed_queries: queries_to_run,
        candidates: deduped,
        source_statuses: statuses,
        gap_reports,
    }
}

fn candidate_rank(c: &SearchCandidate) -> (u8, u8, u32) {
    let mode_score = match c.download_mode {
        DownloadMode::DiretoLote => 3,
        DownloadMode::AssistidoNavegador => 2,
        DownloadMode::ReferenciaCruzada => 1,
    };
    let pd_score = u8::from(c.public_domain);
    let conf = (c.confidence_score * 100.0) as u32;
    (mode_score, pd_score, conf)
}

fn strip_volume_suffix(title: &str) -> String {
    let norm = normalize_text(title);
    for marker in [
        " tom ", " tomus ", " tomo ", " vol ", " volume ", " band ", " bd ",
    ] {
        if let Some((head, _)) = norm.split_once(marker) {
            if head.len() >= 6 {
                return head.trim().to_string();
            }
        }
    }
    norm
}

/// Remove duplicatas exatas entre fontes preservando links alternativos e ordenando por qualidade.
pub fn deduplicate_and_rank(mut items: Vec<SearchCandidate>) -> Vec<SearchCandidate> {
    items.sort_by_key(|a| std::cmp::Reverse(candidate_rank(a)));

    let mut seen_ids = HashSet::new();
    let mut index_by_sig: HashMap<String, usize> = HashMap::new();
    let mut out: Vec<SearchCandidate> = Vec::new();

    for item in items {
        if !seen_ids.insert(item.source_id.clone()) {
            continue;
        }
        let sig = format!(
            "{}|{}|{}|{}",
            normalize_text(&item.title),
            item.year.unwrap_or(0),
            item.division.format_code(),
            normalize_text(item.primary_author())
        );

        // Não funde entradas de referência cruzada genéricas sem título real equivalente
        if item.download_mode != DownloadMode::ReferenciaCruzada {
            if let Some(&existing_idx) = index_by_sig.get(&sig) {
                if let Some(link) = item.viewer_url.or(item.pdf_url) {
                    if !out[existing_idx].alternate_links.contains(&link) {
                        out[existing_idx].alternate_links.push(link);
                    }
                }
                continue;
            }
            index_by_sig.insert(sig, out.len());
        }
        out.push(item);
    }
    out
}
