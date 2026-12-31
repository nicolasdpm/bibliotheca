//! Conector **HAL (Hyper Articles en Ligne)** — repositório aberto francês com PDF direto.

use bibliotheca_core::volumes::extract_division_and_year;
use reqwest::Client;
use serde::Deserialize;

use crate::models::{DownloadMode, Result, SearchCandidate, SourceError, SourceKind};

const DEFAULT_BASE: &str = "https://api.archives-ouvertes.fr";

#[derive(Debug, Deserialize)]
struct HalResp {
    response: Option<HalBody>,
}

#[derive(Debug, Deserialize)]
struct HalBody {
    #[serde(default)]
    docs: Vec<HalDoc>,
}

#[derive(Debug, Deserialize)]
struct HalDoc {
    docid: Option<StringOrNum>,
    #[serde(default)]
    title_s: Vec<String>,
    #[serde(rename = "authFullName_s", default)]
    auth_full_name_s: Vec<String>,
    #[serde(rename = "producedDateY_i")]
    produced_date_y_i: Option<u16>,
    #[serde(rename = "fileMain_s")]
    file_main_s: Option<String>,
    uri_s: Option<String>,
    #[serde(default)]
    language_s: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum StringOrNum {
    Str(String),
    Num(u64),
}

impl StringOrNum {
    fn as_string(&self) -> String {
        match self {
            Self::Str(s) => s.clone(),
            Self::Num(n) => n.to_string(),
        }
    }
}

/// Busca publicações filosóficas com PDF direto na API aberta do HAL.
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
    let clean = crate::sources::escape_solr_term(trimmed);
    if clean.is_empty() {
        return Ok(Vec::new());
    }
    let q_expr = if clean.contains(' ') {
        format!("\"{clean}\"")
    } else {
        clean
    };
    let rows = limit.clamp(1, 50);
    let url = format!(
        "{}/search/?q={}&fq=submitType_s:file&rows={rows}&wt=json&fl=docid,title_s,authFullName_s,producedDateY_i,fileMain_s,uri_s,language_s",
        base_url.trim_end_matches('/'),
        urlencoding::encode(&q_expr)
    );

    let resp = client
        .get(&url)
        .send()
        .await
        .map_err(|source| SourceError::http("HAL", source))?;
    if !resp.status().is_success() {
        return Err(SourceError::Parse {
            source_name: "HAL".into(),
            message: format!("Status HTTP {}", resp.status()),
        });
    }

    let payload: HalResp = resp.json().await.map_err(|e| SourceError::Parse {
        source_name: "HAL".into(),
        message: e.to_string(),
    })?;

    let docs = payload.response.map(|r| r.docs).unwrap_or_default();
    let mut out = Vec::new();
    for doc in docs {
        let Some(id_raw) = doc.docid.map(|d| d.as_string()) else {
            continue;
        };
        let title = doc
            .title_s
            .into_iter()
            .next()
            .unwrap_or_else(|| format!("HAL {id_raw}"));
        let (division, title_year) = extract_division_and_year(&title);
        let raw_file = doc
            .file_main_s
            .filter(|u| u.starts_with("http://") || u.starts_with("https://"));
        let is_pdf_url = raw_file.as_deref().is_some_and(|u| {
            let low = u.to_ascii_lowercase();
            low.ends_with(".pdf") || low.contains(".pdf?")
        });
        let pdf_url = if is_pdf_url { raw_file } else { None };
        let has_pdf = pdf_url.is_some();
        out.push(SearchCandidate {
            source: SourceKind::Hal,
            source_id: format!("hal:{id_raw}"),
            title,
            authors: doc.auth_full_name_s,
            year: doc.produced_date_y_i.or(title_year),
            edition_or_place: Some("HAL Archives-Ouvertes".into()),
            language: doc.language_s.into_iter().next(),
            page_count: None,
            division,
            download_mode: if has_pdf {
                DownloadMode::DiretoLote
            } else {
                DownloadMode::AssistidoNavegador
            },
            pdf_url,
            viewer_url: doc.uri_s,
            public_domain: doc
                .produced_date_y_i
                .or(title_year)
                .is_some_and(|y| y <= 1929),
            confidence_score: if has_pdf { 0.80 } else { 0.62 },
            alternate_links: Vec::new(),
        });
    }
    Ok(out)
}
