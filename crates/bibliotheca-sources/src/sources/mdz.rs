//! Conector **MDZ / Bayerische Staatsbibliothek (Munique)** — API Digitale Sammlungen (PDF direto).

use bibliotheca_core::volumes::extract_division_and_year;
use reqwest::Client;
use serde::Deserialize;

use crate::models::{DownloadMode, Result, SearchCandidate, SourceError, SourceKind};

const DEFAULT_BASE: &str = "https://api.digitale-sammlungen.de";
const VIEWER_BASE: &str = "https://www.digitale-sammlungen.de";

#[derive(Debug, Deserialize)]
struct MdzSearchResp {
    #[serde(default)]
    items: Vec<MdzItem>,
}

#[derive(Debug, Deserialize)]
struct MdzItem {
    #[serde(rename = "id")]
    id: Option<String>,
    #[serde(rename = "manifestUrl")]
    manifest_url: Option<String>,
    title: Option<String>,
    #[serde(default)]
    authors: Vec<String>,
    #[serde(rename = "publicationDate")]
    publication_date: Option<String>,
    #[serde(rename = "publicationPlaces", default)]
    publication_places: Vec<String>,
    #[serde(default)]
    languages: Vec<String>,
    #[serde(rename = "volumeNumber")]
    volume_number: Option<String>,
}

/// Busca edições históricas/escolásticas na MDZ (Bayerische Staatsbibliothek).
pub async fn search(client: &Client, query: &str, limit: usize) -> Result<Vec<SearchCandidate>> {
    search_with_base(client, DEFAULT_BASE, query, limit).await
}

pub async fn search_with_base(
    client: &Client,
    base_url: &str,
    query: &str,
    limit: usize,
) -> Result<Vec<SearchCandidate>> {
    let url = format!(
        "{}/iiif/search/v1/search?q={}&size={limit}",
        base_url.trim_end_matches('/'),
        urlencoding::encode(query.trim())
    );

    let resp = client
        .get(&url)
        .send()
        .await
        .map_err(|source| SourceError::Http {
            source_name: "MDZ Munique".into(),
            source,
        })?;

    let payload: MdzSearchResp = resp.json().await.map_err(|e| SourceError::Parse {
        source_name: "MDZ Munique".into(),
        message: e.to_string(),
    })?;

    let mut out = Vec::with_capacity(payload.items.len());
    for item in payload.items {
        let bsb_id = item
            .id
            .or_else(|| {
                item.manifest_url.as_deref().and_then(|u| {
                    u.split('/')
                        .find(|seg| seg.starts_with("bsb"))
                        .map(ToOwned::to_owned)
                })
            })
            .unwrap_or_default();
        if bsb_id.is_empty() {
            continue;
        }
        let title = item.title.unwrap_or_else(|| bsb_id.clone());
        let probe = format!(
            "{title} {} {}",
            item.volume_number.as_deref().unwrap_or(""),
            item.publication_date.as_deref().unwrap_or("")
        );
        let (division, year) = extract_division_and_year(&probe);
        let pdf_url = format!("{VIEWER_BASE}/en/view/{bsb_id}/pdf");
        let viewer_url = format!("{VIEWER_BASE}/en/view/{bsb_id}");

        out.push(SearchCandidate {
            source: SourceKind::Mdz,
            source_id: format!("mdz:{bsb_id}"),
            title,
            authors: item.authors,
            year,
            edition_or_place: item.publication_places.into_iter().next(),
            language: item.languages.into_iter().next(),
            page_count: None,
            division,
            download_mode: DownloadMode::DiretoLote,
            pdf_url: Some(pdf_url),
            viewer_url: Some(viewer_url),
            public_domain: true,
            confidence_score: 0.91,
            alternate_links: Vec::new(),
        });
    }
    Ok(out)
}
