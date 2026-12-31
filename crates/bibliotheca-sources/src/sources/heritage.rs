//! Conectores opcionais BYOK: **Europeana** e **DPLA** (ativados com chave própria do usuário).

use bibliotheca_core::volumes::extract_division_and_year;
use reqwest::Client;
use serde::Deserialize;

use crate::models::{DownloadMode, Result, SearchCandidate, SourceError, SourceKind};

const EUROPEANA_BASE: &str = "https://api.europeana.eu";
const DPLA_BASE: &str = "https://api.dp.la";

#[derive(Debug, Deserialize)]
struct EuropeanaResp {
    #[serde(default)]
    items: Vec<EuropeanaItem>,
}

#[derive(Debug, Deserialize)]
struct EuropeanaItem {
    id: String,
    #[serde(default)]
    title: Vec<String>,
    #[serde(rename = "dcCreator", default)]
    dc_creator: Vec<String>,
    #[serde(default)]
    year: Vec<String>,
    #[serde(default)]
    language: Vec<String>,
    #[serde(rename = "edmIsShownAt", default)]
    edm_is_shown_at: Vec<String>,
    #[serde(rename = "edmIsShownBy", default)]
    edm_is_shown_by: Vec<String>,
}

/// Busca na Europeana v2 (requer `api_key` gratuita cadastrada pelo usuário).
pub async fn search_europeana(
    client: &Client,
    query: &str,
    limit: usize,
    api_key: Option<&str>,
) -> Result<Vec<SearchCandidate>> {
    search_europeana_with_base(client, EUROPEANA_BASE, query, limit, api_key).await
}

pub async fn search_europeana_with_base(
    client: &Client,
    base_url: &str,
    query: &str,
    limit: usize,
    api_key: Option<&str>,
) -> Result<Vec<SearchCandidate>> {
    let key = api_key
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| SourceError::MissingApiKey("Europeana".into()))?;

    let url = format!(
        "{}/record/v2/search.json?wskey={}&query={}&qf=TYPE:TEXT&rows={limit}",
        base_url.trim_end_matches('/'),
        urlencoding::encode(key),
        urlencoding::encode(query.trim())
    );
    let resp = client
        .get(&url)
        .send()
        .await
        .map_err(|source| SourceError::http("Europeana", source))?;
    if !resp.status().is_success() {
        return Err(SourceError::Parse {
            source_name: "Europeana".into(),
            message: format!("Status HTTP {}", resp.status()),
        });
    }
    let payload: EuropeanaResp = resp.json().await.map_err(|e| SourceError::Parse {
        source_name: "Europeana".into(),
        message: e.to_string(),
    })?;

    let mut out = Vec::new();
    for item in payload.items {
        let title = item
            .title
            .into_iter()
            .next()
            .unwrap_or_else(|| item.id.clone());
        let (division, title_year) = extract_division_and_year(&title);
        let year = item
            .year
            .first()
            .and_then(|s| s.get(..4))
            .and_then(|p| p.parse::<u16>().ok())
            .or(title_year);
        let direct_pdf = item
            .edm_is_shown_by
            .into_iter()
            .find(|u| u.to_ascii_lowercase().contains(".pdf"));
        let viewer = item.edm_is_shown_at.into_iter().next();

        out.push(SearchCandidate {
            source: SourceKind::Europeana,
            source_id: format!("europeana:{}", item.id),
            title,
            authors: item.dc_creator,
            year,
            edition_or_place: None,
            language: item.language.into_iter().next(),
            page_count: None,
            division,
            download_mode: if direct_pdf.is_some() {
                DownloadMode::DiretoLote
            } else {
                DownloadMode::AssistidoNavegador
            },
            pdf_url: direct_pdf,
            viewer_url: viewer,
            public_domain: true,
            confidence_score: 0.78,
            alternate_links: Vec::new(),
        });
    }
    Ok(out)
}

#[derive(Debug, Deserialize)]
struct DplaResp {
    #[serde(default)]
    docs: Vec<DplaDoc>,
}

#[derive(Debug, Deserialize)]
struct DplaDoc {
    id: String,
    #[serde(rename = "isShownAt")]
    is_shown_at: Option<String>,
    #[serde(rename = "sourceResource")]
    source_resource: Option<DplaSourceResource>,
}

#[derive(Debug, Deserialize)]
struct DplaSourceResource {
    title: Option<Vec<String>>,
    #[serde(default)]
    creator: Vec<String>,
    date: Option<DplaDate>,
}

#[derive(Debug, Deserialize)]
struct DplaDate {
    #[serde(rename = "displayDate")]
    display_date: Option<String>,
}

/// Busca na Digital Public Library of America (requer `api_key` gratuita).
pub async fn search_dpla(
    client: &Client,
    query: &str,
    limit: usize,
    api_key: Option<&str>,
) -> Result<Vec<SearchCandidate>> {
    search_dpla_with_base(client, DPLA_BASE, query, limit, api_key).await
}

pub async fn search_dpla_with_base(
    client: &Client,
    base_url: &str,
    query: &str,
    limit: usize,
    api_key: Option<&str>,
) -> Result<Vec<SearchCandidate>> {
    let key = api_key
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| SourceError::MissingApiKey("DPLA".into()))?;

    let url = format!(
        "{}/v2/items?q={}&page_size={limit}&api_key={}",
        base_url.trim_end_matches('/'),
        urlencoding::encode(query.trim()),
        urlencoding::encode(key)
    );
    let resp = client
        .get(&url)
        .send()
        .await
        .map_err(|source| SourceError::http("DPLA", source))?;
    if !resp.status().is_success() {
        return Err(SourceError::Parse {
            source_name: "DPLA".into(),
            message: format!("Status HTTP {}", resp.status()),
        });
    }
    let payload: DplaResp = resp.json().await.map_err(|e| SourceError::Parse {
        source_name: "DPLA".into(),
        message: e.to_string(),
    })?;

    let mut out = Vec::new();
    for doc in payload.docs {
        let sr = doc.source_resource;
        let title = sr
            .as_ref()
            .and_then(|s| s.title.as_ref())
            .and_then(|t| t.first())
            .cloned()
            .unwrap_or_else(|| doc.id.clone());
        let authors = sr.as_ref().map(|s| s.creator.clone()).unwrap_or_default();
        let date_str = sr
            .as_ref()
            .and_then(|s| s.date.as_ref())
            .and_then(|d| d.display_date.as_deref())
            .unwrap_or("");
        let (division, year) = extract_division_and_year(&format!("{title} {date_str}"));

        out.push(SearchCandidate {
            source: SourceKind::Dpla,
            source_id: format!("dpla:{}", doc.id),
            title,
            authors,
            year,
            edition_or_place: None,
            language: None,
            page_count: None,
            division,
            download_mode: DownloadMode::AssistidoNavegador,
            pdf_url: None,
            viewer_url: doc.is_shown_at,
            public_domain: true,
            confidence_score: 0.70,
            alternate_links: Vec::new(),
        });
    }
    Ok(out)
}
