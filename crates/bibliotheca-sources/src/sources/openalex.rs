//! Conector **OpenAlex** — catálogo aberto mundial de literatura acadêmica em acesso aberto.

use bibliotheca_core::volumes::extract_division_and_year;
use reqwest::Client;
use serde::Deserialize;

use crate::models::{DownloadMode, Result, SearchCandidate, SourceError, SourceKind};

const DEFAULT_BASE: &str = "https://api.openalex.org";

#[derive(Debug, Deserialize)]
struct OpenAlexResp {
    #[serde(default)]
    results: Vec<OpenAlexWork>,
}

#[derive(Debug, Deserialize)]
struct OpenAlexWork {
    id: String,
    title: Option<String>,
    display_name: Option<String>,
    publication_year: Option<u16>,
    language: Option<String>,
    doi: Option<String>,
    #[serde(default)]
    authorships: Vec<OpenAlexAuthorship>,
    best_oa_location: Option<OpenAlexLocation>,
    primary_location: Option<OpenAlexLocation>,
}

#[derive(Debug, Deserialize)]
struct OpenAlexAuthorship {
    author: Option<OpenAlexAuthor>,
}

#[derive(Debug, Deserialize)]
struct OpenAlexAuthor {
    display_name: Option<String>,
}

#[derive(Debug, Deserialize)]
struct OpenAlexLocation {
    pdf_url: Option<String>,
    landing_page_url: Option<String>,
}

/// Busca obras e artigos acadêmicos Open Access no OpenAlex.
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
    let per_page = limit.clamp(1, 30);
    let url = format!(
        "{}/works?search={}&filter=open_access.is_oa:true&per-page={per_page}",
        base_url.trim_end_matches('/'),
        urlencoding::encode(&q_expr)
    );

    let resp = client
        .get(&url)
        .send()
        .await
        .map_err(|source| SourceError::http("OpenAlex", source))?;
    if !resp.status().is_success() {
        return Err(SourceError::Parse {
            source_name: "OpenAlex".into(),
            message: format!("Status HTTP {}", resp.status()),
        });
    }

    let payload: OpenAlexResp = resp.json().await.map_err(|e| SourceError::Parse {
        source_name: "OpenAlex".into(),
        message: e.to_string(),
    })?;

    let mut out = Vec::new();
    for work in payload.results {
        let title = work
            .title
            .or(work.display_name)
            .unwrap_or_else(|| work.id.clone());
        let (division, title_year) = extract_division_and_year(&title);
        let authors: Vec<String> = work
            .authorships
            .into_iter()
            .filter_map(|a| a.author.and_then(|au| au.display_name))
            .collect();
        let pdf_url = work
            .best_oa_location
            .as_ref()
            .and_then(|l| l.pdf_url.clone())
            .or_else(|| {
                work.primary_location
                    .as_ref()
                    .and_then(|l| l.pdf_url.clone())
            })
            .filter(|u| u.starts_with("http://") || u.starts_with("https://"));
        let viewer_url = work
            .best_oa_location
            .as_ref()
            .and_then(|l| l.landing_page_url.clone())
            .or_else(|| {
                work.primary_location
                    .as_ref()
                    .and_then(|l| l.landing_page_url.clone())
            })
            .or(work.doi);
        let short_id = work.id.rsplit('/').next().unwrap_or(&work.id).to_string();
        let is_direct = pdf_url
            .as_deref()
            .is_some_and(|u| u.to_ascii_lowercase().contains(".pdf"));

        out.push(SearchCandidate {
            source: SourceKind::OpenAlex,
            source_id: format!("openalex:{short_id}"),
            title,
            authors,
            year: work.publication_year.or(title_year),
            edition_or_place: Some("OpenAlex (Open Access)".into()),
            language: work.language,
            page_count: None,
            division,
            download_mode: if is_direct {
                DownloadMode::DiretoLote
            } else {
                DownloadMode::AssistidoNavegador
            },
            pdf_url: if is_direct { pdf_url } else { None },
            viewer_url: viewer_url.or(Some(work.id)),
            public_domain: work
                .publication_year
                .or(title_year)
                .is_some_and(|y| y <= 1929),
            confidence_score: if is_direct { 0.78 } else { 0.62 },
            alternate_links: Vec::new(),
        });
    }
    Ok(out)
}
