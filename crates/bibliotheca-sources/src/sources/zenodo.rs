//! Conector **Zenodo** (CERN) — repositório aberto de livros, edições e monografias em PDF.

use bibliotheca_core::volumes::extract_division_and_year;
use reqwest::Client;
use serde::Deserialize;

use crate::models::{DownloadMode, Result, SearchCandidate, SourceError, SourceKind};

const DEFAULT_BASE: &str = "https://zenodo.org";

#[derive(Debug, Deserialize)]
struct ZenodoResp {
    hits: Option<ZenodoHits>,
}

#[derive(Debug, Deserialize)]
struct ZenodoHits {
    #[serde(default)]
    hits: Vec<ZenodoRecord>,
}

#[derive(Debug, Deserialize)]
struct ZenodoRecord {
    id: u64,
    doi_url: Option<String>,
    metadata: Option<ZenodoMetadata>,
    #[serde(default)]
    files: Vec<ZenodoFile>,
    links: Option<ZenodoLinks>,
}

#[derive(Debug, Deserialize)]
struct ZenodoMetadata {
    title: Option<String>,
    publication_date: Option<String>,
    #[serde(default)]
    creators: Vec<ZenodoCreator>,
    language: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ZenodoCreator {
    name: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ZenodoFile {
    key: Option<String>,
    size: Option<u64>,
    links: Option<ZenodoFileLinks>,
}

#[derive(Debug, Deserialize)]
struct ZenodoFileLinks {
    #[serde(rename = "self")]
    self_url: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ZenodoLinks {
    self_html: Option<String>,
}

/// Busca publicações em acesso aberto no Zenodo filtrando arquivos PDF diretos.
pub async fn search(client: &Client, query: &str, limit: usize) -> Result<Vec<SearchCandidate>> {
    search_with_base(client, DEFAULT_BASE, query, limit).await
}

pub async fn search_with_base(
    client: &Client,
    base_url: &str,
    query: &str,
    limit: usize,
) -> Result<Vec<SearchCandidate>> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let q_expr = if trimmed.contains(' ') {
        format!("\"{}\"", trimmed.replace('"', ""))
    } else {
        trimmed.to_string()
    };
    let size = limit.clamp(1, 30);
    let url = format!(
        "{}/api/records?q={}&type=publication&access_right=open&size={size}",
        base_url.trim_end_matches('/'),
        urlencoding::encode(&q_expr)
    );

    let resp = client
        .get(&url)
        .send()
        .await
        .map_err(|source| SourceError::http("Zenodo", source))?;
    if !resp.status().is_success() {
        return Err(SourceError::Parse {
            source_name: "Zenodo".into(),
            message: format!("Status HTTP {}", resp.status()),
        });
    }

    let payload: ZenodoResp = resp.json().await.map_err(|e| SourceError::Parse {
        source_name: "Zenodo".into(),
        message: e.to_string(),
    })?;

    let records = payload.hits.map(|h| h.hits).unwrap_or_default();
    let mut out = Vec::new();
    for rec in records {
        let meta = rec.metadata;
        let title = meta
            .as_ref()
            .and_then(|m| m.title.clone())
            .unwrap_or_else(|| format!("Zenodo {}", rec.id));
        let authors: Vec<String> = meta
            .as_ref()
            .map(|m| m.creators.iter().filter_map(|c| c.name.clone()).collect())
            .unwrap_or_default();
        let pub_date = meta
            .as_ref()
            .and_then(|m| m.publication_date.as_deref())
            .unwrap_or("");
        let (division, title_year) = extract_division_and_year(&title);
        let year = pub_date
            .get(..4)
            .and_then(|y| y.parse::<u16>().ok())
            .or(title_year);
        let lang = meta.and_then(|m| m.language);

        // Escolhe o maior PDF disponível no registro
        let mut pdf_files: Vec<(u64, String)> = rec
            .files
            .into_iter()
            .filter(|f| {
                f.key
                    .as_deref()
                    .is_some_and(|k| k.to_ascii_lowercase().ends_with(".pdf"))
            })
            .filter_map(|f| {
                let u = f.links?.self_url?;
                Some((f.size.unwrap_or(0), u))
            })
            .collect();
        pdf_files.sort_by_key(|(sz, _)| std::cmp::Reverse(*sz));
        let pdf_url = pdf_files
            .into_iter()
            .map(|(_, u)| u)
            .find(|u| u.starts_with("http://") || u.starts_with("https://"));
        let has_pdf = pdf_url.is_some();

        let viewer_url = rec
            .links
            .and_then(|l| l.self_html)
            .or(rec.doi_url)
            .filter(|u| u.starts_with("http://") || u.starts_with("https://"))
            .or_else(|| {
                Some(format!(
                    "{}/records/{}",
                    base_url.trim_end_matches('/'),
                    rec.id
                ))
            });

        out.push(SearchCandidate {
            source: SourceKind::Zenodo,
            source_id: format!("zenodo:{}", rec.id),
            title,
            authors,
            year,
            edition_or_place: Some("Zenodo (CERN)".into()),
            language: lang,
            page_count: None,
            division,
            download_mode: if has_pdf {
                DownloadMode::DiretoLote
            } else {
                DownloadMode::AssistidoNavegador
            },
            pdf_url,
            viewer_url,
            public_domain: year.is_some_and(|y| y <= 1929),
            confidence_score: if has_pdf { 0.80 } else { 0.60 },
            alternate_links: Vec::new(),
        });
    }
    Ok(out)
}
