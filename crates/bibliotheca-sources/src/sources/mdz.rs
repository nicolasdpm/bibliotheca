//! Conector **MDZ / Bayerische Staatsbibliothek (Munique)**.
//! Como o antigo endpoint IIIF Search da BSB foi descontinuado (404), consulta
//! prioritariamente os acervos digitalizados da *Bavarian State Library* hospedados
//! com PDF direto no Internet Archive e mantém link assistido para a busca oficial MDZ.

use bibliotheca_core::volumes::extract_division_and_year;
use reqwest::Client;
use serde::Deserialize;

use crate::models::{DownloadMode, Result, SearchCandidate, SourceError, SourceKind};

const DEFAULT_BASE: &str = "https://archive.org";
const VIEWER_BASE: &str = "https://www.digitale-sammlungen.de";

#[derive(Debug, Deserialize)]
struct MdzIaResp {
    response: Option<MdzIaBody>,
}

#[derive(Debug, Deserialize)]
struct MdzIaBody {
    #[serde(default)]
    docs: Vec<MdzIaDoc>,
}

#[derive(Debug, Deserialize)]
struct MdzIaDoc {
    identifier: String,
    title: Option<String>,
    #[serde(default)]
    creator: CreatorField,
    year: Option<YearField>,
    date: Option<String>,
    #[serde(default)]
    language: LangField,
    imagecount: Option<u32>,
}

#[derive(Debug, Deserialize, Default)]
#[serde(untagged)]
enum CreatorField {
    One(String),
    Many(Vec<String>),
    #[default]
    None,
}

impl CreatorField {
    fn into_vec(self) -> Vec<String> {
        match self {
            Self::One(s) => vec![s],
            Self::Many(v) => v,
            Self::None => Vec::new(),
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum YearField {
    Num(u16),
    Str(String),
}

#[derive(Debug, Deserialize, Default)]
#[serde(untagged)]
enum LangField {
    One(String),
    Many(Vec<String>),
    #[default]
    None,
}

impl LangField {
    fn first(self) -> Option<String> {
        match self {
            Self::One(s) => Some(s),
            Self::Many(v) => v.into_iter().next(),
            Self::None => None,
        }
    }
}

/// Busca edições históricas/escolásticas da BSB Munique (MDZ) em PDF direto.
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
    let solr = format!(
        "({clean}) AND mediatype:(texts) AND format:(PDF) AND -access-restricted-item:true AND -collection:(inlibrary OR printdisabled) AND (collection:(bavarian_state_library) OR contributor:(\"Bavarian State Library\" OR \"Bayerische Staatsbibliothek\"))"
    );
    let url = format!(
        "{}/advancedsearch.php?q={}&fl[]=identifier&fl[]=title&fl[]=creator&fl[]=year&fl[]=date&fl[]=language&fl[]=imagecount&rows={limit}&output=json",
        base_url.trim_end_matches('/'),
        urlencoding::encode(&solr)
    );

    let resp = client
        .get(&url)
        .send()
        .await
        .map_err(|source| SourceError::http("MDZ Munique", source))?;

    if !resp.status().is_success() {
        return Err(SourceError::Parse {
            source_name: "MDZ Munique".into(),
            message: format!("Status HTTP {}", resp.status()),
        });
    }

    let payload: MdzIaResp = resp.json().await.map_err(|e| SourceError::Parse {
        source_name: "MDZ Munique".into(),
        message: e.to_string(),
    })?;

    let docs = payload.response.map(|r| r.docs).unwrap_or_default();
    if docs.is_empty() {
        return Ok(vec![official_mdz_reference(trimmed)]);
    }

    let mut out = Vec::with_capacity(docs.len());
    for doc in docs {
        let title = doc.title.unwrap_or_else(|| doc.identifier.clone());
        let (division, title_year) = extract_division_and_year(&title);
        let year = match doc.year {
            Some(YearField::Num(n)) if (1450..=2029).contains(&n) => Some(n),
            Some(YearField::Str(s)) => s
                .get(..4)
                .and_then(|p| p.parse::<u16>().ok())
                .filter(|y| (1450..=2029).contains(y)),
            _ => doc
                .date
                .as_deref()
                .and_then(|d| d.get(..4))
                .and_then(|p| p.parse::<u16>().ok())
                .filter(|y| (1450..=2029).contains(y))
                .or(title_year),
        };
        let enc_id = urlencoding::encode(&doc.identifier);
        let pdf_url = format!(
            "{}/download/{enc_id}/{enc_id}.pdf",
            base_url.trim_end_matches('/')
        );
        let viewer_url = format!("{}/details/{enc_id}", base_url.trim_end_matches('/'));
        let official_search = format!(
            "{VIEWER_BASE}/en/search?query={}",
            urlencoding::encode(trimmed)
        );
        out.push(SearchCandidate {
            source: SourceKind::Mdz,
            source_id: format!("mdz:ia:{}", doc.identifier),
            title,
            authors: doc.creator.into_vec(),
            year,
            edition_or_place: Some("Bayerische Staatsbibliothek (Munique)".into()),
            language: doc.language.first(),
            page_count: doc.imagecount,
            division,
            download_mode: DownloadMode::DiretoLote,
            pdf_url: Some(pdf_url),
            viewer_url: Some(viewer_url),
            public_domain: year.is_some_and(|y| y <= 1929),
            confidence_score: 0.90,
            alternate_links: vec![official_search],
        });
    }
    Ok(out)
}

fn official_mdz_reference(query: &str) -> SearchCandidate {
    let url = format!(
        "{VIEWER_BASE}/en/search?query={}",
        urlencoding::encode(query)
    );
    SearchCandidate {
        source: SourceKind::Mdz,
        source_id: format!("mdz:query:{}", urlencoding::encode(query)),
        title: format!("Consultar '{query}' no portal oficial MDZ (Munique)"),
        authors: vec![query.to_string()],
        year: None,
        edition_or_place: Some("MDZ / BSB Munique (Referência)".into()),
        language: None,
        page_count: None,
        division: Default::default(),
        download_mode: DownloadMode::ReferenciaCruzada,
        pdf_url: None,
        viewer_url: Some(url),
        public_domain: true,
        confidence_score: 0.45,
        alternate_links: Vec::new(),
    }
}
