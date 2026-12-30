//! Conector **Gallica BnF** (SRU XML + download direto de PDF via ARK).

use bibliotheca_core::volumes::extract_division_and_year;
use quick_xml::events::Event;
use quick_xml::Reader;
use reqwest::Client;

use crate::models::{DownloadMode, Result, SearchCandidate, SourceError, SourceKind};

const DEFAULT_BASE: &str = "https://gallica.bnf.fr";

/// Busca obras digitalizadas na Gallica (Biblioteca Nacional da França) via SRU XML.
pub async fn search(client: &Client, query: &str, limit: usize) -> Result<Vec<SearchCandidate>> {
    search_with_base(client, DEFAULT_BASE, query, limit).await
}

pub async fn search_with_base(
    client: &Client,
    base_url: &str,
    query: &str,
    limit: usize,
) -> Result<Vec<SearchCandidate>> {
    let cql = format!(
        "(gallica all \"{}\") and (dc.type all \"monographie\")",
        query.replace('"', "")
    );
    let url = format!(
        "{}/SRU?operation=searchRetrieve&version=1.2&maximumRecords={limit}&query={}",
        base_url.trim_end_matches('/'),
        urlencoding::encode(&cql)
    );

    let body = client
        .get(&url)
        .send()
        .await
        .map_err(|source| SourceError::Http {
            source_name: "Gallica BnF".into(),
            source,
        })?
        .text()
        .await
        .map_err(|source| SourceError::Http {
            source_name: "Gallica BnF".into(),
            source,
        })?;

    Ok(parse_sru_xml(&body, base_url))
}

/// Faz parsing seguro do SRU Dublin Core (`oai_dc:dc`) da BnF.
pub fn parse_sru_xml(xml: &str, base_url: &str) -> Vec<SearchCandidate> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);

    let mut results = Vec::new();
    let mut in_dc = false;
    let mut current_tag = String::new();

    let mut title = String::new();
    let mut authors = Vec::new();
    let mut identifiers = Vec::new();
    let mut date_str = String::new();
    let mut lang: Option<String> = None;
    let mut publisher: Option<String> = None;

    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let local = local_name(e.name().as_ref());
                if local == "dc" {
                    in_dc = true;
                    title.clear();
                    authors.clear();
                    identifiers.clear();
                    date_str.clear();
                    lang = None;
                    publisher = None;
                } else if in_dc {
                    current_tag = local;
                }
            }
            Ok(Event::Text(t)) if in_dc && !current_tag.is_empty() => {
                let text = t.unescape().map(|s| s.into_owned()).unwrap_or_default();
                if text.is_empty() {
                    continue;
                }
                match current_tag.as_str() {
                    "title" if title.is_empty() => title = text,
                    "creator" => authors.push(text),
                    "identifier" => identifiers.push(text),
                    "date" if date_str.is_empty() => date_str = text,
                    "language" if lang.is_none() => lang = Some(text),
                    "publisher" if publisher.is_none() => publisher = Some(text),
                    _ => {}
                }
            }
            Ok(Event::End(e)) => {
                let local = local_name(e.name().as_ref());
                if local == "dc" && in_dc {
                    in_dc = false;
                    let ark = identifiers
                        .iter()
                        .find(|i| i.contains("ark:/12148/"))
                        .and_then(|i| {
                            let idx = i.find("ark:/12148/")?;
                            Some(i[idx..].trim_end_matches('/').to_string())
                        });
                    if let Some(ark_id) = ark {
                        let (division, title_year) = extract_division_and_year(&title);
                        let (_, d_year) = extract_division_and_year(&date_str);
                        let base = base_url.trim_end_matches('/');
                        let pdf_url = format!("{base}/{ark_id}.pdf");
                        let viewer_url = format!("{base}/{ark_id}");
                        results.push(SearchCandidate {
                            source: SourceKind::Gallica,
                            source_id: format!("gallica:{ark_id}"),
                            title: if title.is_empty() {
                                ark_id.clone()
                            } else {
                                title.clone()
                            },
                            authors: authors.clone(),
                            year: d_year.or(title_year),
                            edition_or_place: publisher.clone(),
                            language: lang.clone(),
                            page_count: None,
                            division,
                            download_mode: DownloadMode::DiretoLote,
                            pdf_url: Some(pdf_url),
                            viewer_url: Some(viewer_url),
                            public_domain: true,
                            confidence_score: 0.88,
                            alternate_links: Vec::new(),
                        });
                    }
                    current_tag.clear();
                } else if in_dc && local == current_tag {
                    current_tag.clear();
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    results
}

fn local_name(raw: &[u8]) -> String {
    let s = String::from_utf8_lossy(raw);
    s.rsplit(':').next().unwrap_or(&s).to_ascii_lowercase()
}
