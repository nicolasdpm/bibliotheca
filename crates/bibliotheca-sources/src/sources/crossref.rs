//! Fontes de referência cruzada: **Open Library**, **PRDL** e **HathiTrust**.
//! Auxiliam na conferência de edições, estrutura de *Opera Omnia* e tomos faltantes.

use bibliotheca_core::volumes::extract_division_and_year;
use reqwest::Client;
use serde::Deserialize;

use crate::models::{DownloadMode, Result, SearchCandidate, SourceError, SourceKind};

const OL_BASE: &str = "https://openlibrary.org";
const PRDL_BASE: &str = "https://www.prdl.org";
const HATHI_BASE: &str = "https://catalog.hathitrust.org";

#[derive(Debug, Deserialize)]
struct OlResp {
    #[serde(default)]
    docs: Vec<OlDoc>,
}

#[derive(Debug, Deserialize)]
struct OlDoc {
    key: String,
    title: Option<String>,
    #[serde(default)]
    author_name: Vec<String>,
    first_publish_year: Option<u16>,
    #[serde(default)]
    language: Vec<String>,
    #[serde(default)]
    publisher: Vec<String>,
    #[serde(default)]
    ia: Vec<String>,
    number_of_pages_median: Option<u32>,
}

/// Busca no Open Library (quando há identificador `ia`, promove também o link direto de PDF!).
pub async fn search_open_library(
    client: &Client,
    query: &str,
    limit: usize,
) -> Result<Vec<SearchCandidate>> {
    search_open_library_with_base(client, OL_BASE, query, limit).await
}

pub async fn search_open_library_with_base(
    client: &Client,
    base_url: &str,
    query: &str,
    limit: usize,
) -> Result<Vec<SearchCandidate>> {
    let url = format!(
        "{}/search.json?q={}&limit={limit}",
        base_url.trim_end_matches('/'),
        urlencoding::encode(query.trim())
    );
    let resp = client
        .get(&url)
        .send()
        .await
        .map_err(|source| SourceError::Http {
            source_name: "Open Library".into(),
            source,
        })?;
    let payload: OlResp = resp.json().await.map_err(|e| SourceError::Parse {
        source_name: "Open Library".into(),
        message: e.to_string(),
    })?;

    let mut out = Vec::new();
    for doc in payload.docs {
        let title = doc.title.unwrap_or_else(|| doc.key.clone());
        let (division, title_year) = extract_division_and_year(&title);
        let ia_id = doc.ia.into_iter().next();
        let (download_mode, pdf_url) = if let Some(ref id) = ia_id {
            (
                DownloadMode::DiretoLote,
                Some(format!("https://archive.org/download/{id}/{id}.pdf")),
            )
        } else {
            (DownloadMode::ReferenciaCruzada, None)
        };
        let viewer_url = format!("{}{}", base_url.trim_end_matches('/'), doc.key);

        out.push(SearchCandidate {
            source: SourceKind::OpenLibrary,
            source_id: format!("ol:{}", doc.key),
            title,
            authors: doc.author_name,
            year: doc.first_publish_year.or(title_year),
            edition_or_place: doc.publisher.into_iter().next(),
            language: doc.language.into_iter().next(),
            page_count: doc.number_of_pages_median,
            division,
            download_mode,
            pdf_url,
            viewer_url: Some(viewer_url),
            public_domain: ia_id.is_some(),
            confidence_score: if ia_id.is_some() { 0.80 } else { 0.60 },
            alternate_links: Vec::new(),
        });
    }
    Ok(out)
}

/// Gera referência cruzada para a **Post-Reformation Digital Library (PRDL)**,
/// essencial para checagem de autores escolásticos e pós-reforma.
pub async fn search_prdl(
    _client: &Client,
    query: &str,
    _limit: usize,
) -> Result<Vec<SearchCandidate>> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let search_url = format!("{PRDL_BASE}/search.php?q={}", urlencoding::encode(trimmed));
    Ok(vec![SearchCandidate {
        source: SourceKind::Prdl,
        source_id: format!("prdl:query:{}", urlencoding::encode(trimmed)),
        title: format!("Consultar '{trimmed}' na Post-Reformation Digital Library (PRDL)"),
        authors: vec![trimmed.to_string()],
        year: None,
        edition_or_place: Some("PRDL (Referência cruzada)".into()),
        language: Some("la".into()),
        page_count: None,
        division: Default::default(),
        download_mode: DownloadMode::ReferenciaCruzada,
        pdf_url: None,
        viewer_url: Some(search_url),
        public_domain: true,
        confidence_score: 0.50,
        alternate_links: Vec::new(),
    }])
}

/// Gera link de catálogo **HathiTrust** (e permite checar edições via Bib API quando há OCLC/LCCN).
pub async fn search_hathitrust(
    _client: &Client,
    query: &str,
    _limit: usize,
) -> Result<Vec<SearchCandidate>> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let search_url = format!(
        "{HATHI_BASE}/Search/Home?lookfor={}&type=all",
        urlencoding::encode(trimmed)
    );
    Ok(vec![SearchCandidate {
        source: SourceKind::HathiTrust,
        source_id: format!("hathi:query:{}", urlencoding::encode(trimmed)),
        title: format!("Consultar '{trimmed}' no HathiTrust (verificação de tomos e edições)"),
        authors: vec![trimmed.to_string()],
        year: None,
        edition_or_place: Some("HathiTrust (Referência cruzada)".into()),
        language: None,
        page_count: None,
        division: Default::default(),
        download_mode: DownloadMode::ReferenciaCruzada,
        pdf_url: None,
        viewer_url: Some(search_url),
        public_domain: true,
        confidence_score: 0.52,
        alternate_links: Vec::new(),
    }])
}
