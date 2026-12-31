//! Conector **Internet Archive** (busca avançada + seleção inteligente do melhor PDF direto).

use bibliotheca_core::volumes::extract_division_and_year;
use reqwest::Client;
use serde::Deserialize;

use crate::models::{DownloadMode, Result, SearchCandidate, SourceError, SourceKind};

const DEFAULT_BASE: &str = "https://archive.org";

#[derive(Debug, Deserialize)]
struct IaSearchResponse {
    response: Option<IaResponseBody>,
}

#[derive(Debug, Deserialize)]
struct IaResponseBody {
    #[serde(default)]
    docs: Vec<IaDoc>,
}

#[derive(Debug, Deserialize)]
struct IaDoc {
    identifier: String,
    title: Option<String>,
    #[serde(default)]
    creator: CreatorField,
    year: Option<YearField>,
    date: Option<String>,
    #[serde(default)]
    language: LanguageField,
    publisher: Option<CreatorField>,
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
enum LanguageField {
    One(String),
    Many(Vec<String>),
    #[default]
    None,
}

impl LanguageField {
    fn first(self) -> Option<String> {
        match self {
            Self::One(s) => Some(s),
            Self::Many(v) => v.into_iter().next(),
            Self::None => None,
        }
    }
}

/// Busca PDFs de domínio público no Internet Archive.
pub async fn search(client: &Client, query: &str, limit: usize) -> Result<Vec<SearchCandidate>> {
    search_with_base(client, DEFAULT_BASE, query, limit).await
}

/// Variante com `base_url` parametrizável (permite testes de contrato com `wiremock`).
pub async fn search_with_base(
    client: &Client,
    base_url: &str,
    query: &str,
    limit: usize,
) -> Result<Vec<SearchCandidate>> {
    let clean = crate::sources::escape_solr_term(query);
    if clean.is_empty() {
        return Ok(Vec::new());
    }
    let q = format!(
        "(title:(\"{clean}\")^4 OR creator:(\"{clean}\")^4 OR ({clean})) AND mediatype:(texts) AND format:(PDF) AND -access-restricted-item:true AND -collection:(inlibrary OR printdisabled)"
    );
    let encoded_q = urlencoding::encode(&q);
    let url = format!(
        "{}/advancedsearch.php?q={encoded_q}&fl[]=identifier&fl[]=title&fl[]=creator&fl[]=year&fl[]=date&fl[]=language&fl[]=publisher&fl[]=imagecount&rows={limit}&output=json",
        base_url.trim_end_matches('/')
    );

    let resp = client
        .get(&url)
        .send()
        .await
        .map_err(|source| SourceError::http("Internet Archive", source))?;

    if !resp.status().is_success() {
        return Err(SourceError::Parse {
            source_name: "Internet Archive".into(),
            message: format!("Status HTTP {}", resp.status()),
        });
    }

    let payload: IaSearchResponse = resp.json().await.map_err(|e| SourceError::Parse {
        source_name: "Internet Archive".into(),
        message: e.to_string(),
    })?;

    let docs = payload.response.map(|r| r.docs).unwrap_or_default();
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
        let authors = doc.creator.into_vec();
        let publisher = doc
            .publisher
            .unwrap_or_default()
            .into_vec()
            .into_iter()
            .next();
        let enc_id = urlencoding::encode(&doc.identifier);
        let pdf_url = format!(
            "{}/download/{enc_id}/{enc_id}.pdf",
            base_url.trim_end_matches('/')
        );
        let viewer_url = format!("{}/details/{enc_id}", base_url.trim_end_matches('/'));

        out.push(SearchCandidate {
            source: SourceKind::InternetArchive,
            source_id: format!("ia:{}", doc.identifier),
            title,
            authors,
            year,
            edition_or_place: publisher,
            language: doc.language.first(),
            page_count: doc.imagecount,
            division,
            download_mode: DownloadMode::DiretoLote,
            pdf_url: Some(pdf_url),
            viewer_url: Some(viewer_url),
            public_domain: year.is_some_and(|y| y <= 1929),
            confidence_score: 0.90,
            alternate_links: Vec::new(),
        });
    }
    Ok(out)
}

#[derive(Debug, Deserialize)]
struct IaMetadataResp {
    #[serde(default)]
    files: Vec<IaFileEntry>,
}

#[derive(Debug, Deserialize)]
struct IaFileEntry {
    name: String,
    format: Option<String>,
    size: Option<String>,
}

/// Resolve o melhor arquivo `.pdf` real dentro de um item do Internet Archive.
pub async fn resolve_best_pdf_url(client: &Client, identifier: &str) -> Result<Option<String>> {
    resolve_best_pdf_url_with_base(client, DEFAULT_BASE, identifier).await
}

pub async fn resolve_best_pdf_url_with_base(
    client: &Client,
    base_url: &str,
    identifier: &str,
) -> Result<Option<String>> {
    let enc_id = urlencoding::encode(identifier);
    let url = format!("{}/metadata/{enc_id}", base_url.trim_end_matches('/'));
    let resp = client
        .get(&url)
        .send()
        .await
        .map_err(|source| SourceError::http("Internet Archive Metadata", source))?;
    if !resp.status().is_success() {
        return Err(SourceError::Parse {
            source_name: "Internet Archive Metadata".into(),
            message: format!("Status HTTP {}", resp.status()),
        });
    }
    let meta: IaMetadataResp = resp.json().await.map_err(|e| SourceError::Parse {
        source_name: "Internet Archive Metadata".into(),
        message: e.to_string(),
    })?;

    let mut pdfs: Vec<(u64, String, bool)> = meta
        .files
        .into_iter()
        .filter(|f| f.name.to_ascii_lowercase().ends_with(".pdf"))
        .map(|f| {
            let sz = f
                .size
                .as_deref()
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(0);
            let is_text_pdf = f
                .format
                .as_deref()
                .map(|fmt| fmt.to_ascii_lowercase().contains("text pdf"))
                .unwrap_or(false);
            (sz, f.name, is_text_pdf)
        })
        .collect();

    // Prefere "Text PDF" e maior tamanho completo (evita stubs/previews).
    pdfs.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| b.0.cmp(&a.0)));
    Ok(pdfs.into_iter().next().map(|(_, name, _)| {
        format!(
            "{}/download/{identifier}/{}",
            base_url.trim_end_matches('/'),
            urlencoding::encode(&name)
        )
    }))
}
