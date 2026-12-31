//! Conector **Google Books API v1** (somente descoberta de PDF + link oficial assistido).
//! Respeita integralmente eventuais CAPTCHAs — jamais realiza contorno ou automação invasiva.

use bibliotheca_core::volumes::extract_division_and_year;
use reqwest::Client;
use serde::Deserialize;

use crate::models::{DownloadMode, Result, SearchCandidate, SourceError, SourceKind};

const DEFAULT_BASE: &str = "https://www.googleapis.com";

#[derive(Debug, Deserialize)]
struct GbResponse {
    #[serde(default)]
    items: Vec<GbItem>,
}

#[derive(Debug, Deserialize)]
struct GbItem {
    id: String,
    #[serde(rename = "volumeInfo")]
    volume_info: GbVolumeInfo,
    #[serde(rename = "accessInfo")]
    access_info: Option<GbAccessInfo>,
}

#[derive(Debug, Deserialize)]
struct GbVolumeInfo {
    title: Option<String>,
    subtitle: Option<String>,
    #[serde(default)]
    authors: Vec<String>,
    publisher: Option<String>,
    #[serde(rename = "publishedDate")]
    published_date: Option<String>,
    #[serde(rename = "pageCount")]
    page_count: Option<u32>,
    language: Option<String>,
    #[serde(rename = "infoLink")]
    info_link: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GbAccessInfo {
    #[serde(rename = "accessViewStatus")]
    access_view_status: Option<String>,
    #[serde(rename = "publicDomain")]
    public_domain: Option<bool>,
    pdf: Option<GbPdfInfo>,
}

#[derive(Debug, Deserialize)]
struct GbPdfInfo {
    #[serde(rename = "isAvailable")]
    is_available: Option<bool>,
}

/// Busca edições em domínio público no Google Books (somente descoberta PDF).
pub async fn search(
    client: &Client,
    query: &str,
    limit: usize,
    api_key: Option<&str>,
) -> Result<Vec<SearchCandidate>> {
    search_with_base(client, DEFAULT_BASE, query, limit, api_key).await
}

pub async fn search_with_base(
    client: &Client,
    base_url: &str,
    query: &str,
    limit: usize,
    api_key: Option<&str>,
) -> Result<Vec<SearchCandidate>> {
    let max_results = limit.clamp(1, 40);
    let mut url = format!(
        "{}/books/v1/volumes?q={}&filter=free-ebooks&maxResults={max_results}",
        base_url.trim_end_matches('/'),
        urlencoding::encode(query.trim())
    );
    if let Some(k) = api_key.filter(|s| !s.trim().is_empty()) {
        url.push_str("&key=");
        url.push_str(&urlencoding::encode(k.trim()));
    }

    let resp = client
        .get(&url)
        .send()
        .await
        .map_err(|source| SourceError::http("Google Books", source))?;

    if resp.status().as_u16() == 429 && api_key.is_none_or(|s| s.trim().is_empty()) {
        return Err(SourceError::MissingApiKey(
            "Google Books (cota anônima excedida — configure uma chave gratuita)".into(),
        ));
    }

    if !resp.status().is_success() {
        return Err(SourceError::Parse {
            source_name: "Google Books".into(),
            message: format!("Status HTTP {}", resp.status()),
        });
    }

    let payload: GbResponse = resp.json().await.map_err(|e| SourceError::Parse {
        source_name: "Google Books".into(),
        message: e.to_string(),
    })?;

    let mut out = Vec::new();
    for item in payload.items {
        let info = item.volume_info;
        let acc = item.access_info;
        let is_pd = acc.as_ref().and_then(|a| a.public_domain).unwrap_or(false)
            || acc
                .as_ref()
                .and_then(|a| a.access_view_status.as_deref())
                .is_some_and(|s| s == "FULL_PUBLIC_DOMAIN");
        let pdf_avail = acc
            .as_ref()
            .and_then(|a| a.pdf.as_ref())
            .and_then(|p| p.is_available)
            .unwrap_or(false);

        if !is_pd && !pdf_avail {
            continue;
        }

        let mut title = info.title.unwrap_or_else(|| item.id.clone());
        if let Some(sub) = info.subtitle.filter(|s| !s.trim().is_empty()) {
            title = format!("{title}: {sub}");
        }
        let probe = format!("{} {}", title, info.published_date.as_deref().unwrap_or(""));
        let (division, year) = extract_division_and_year(&probe);
        let viewer_url = format!(
            "https://books.google.com/books?id={}&printsec=frontcover#v=onepage&q&f=false",
            item.id
        );

        out.push(SearchCandidate {
            source: SourceKind::GoogleBooks,
            source_id: format!("gb:{}", item.id),
            title,
            authors: info.authors,
            year,
            edition_or_place: info.publisher,
            language: info.language,
            page_count: info.page_count,
            division,
            download_mode: DownloadMode::AssistidoNavegador,
            pdf_url: None,
            viewer_url: info.info_link.or(Some(viewer_url)),
            public_domain: is_pd,
            confidence_score: if pdf_avail { 0.86 } else { 0.72 },
            alternate_links: Vec::new(),
        });
    }
    Ok(out)
}
