//! Conector **e-rara.ch** (Acervo suíço de impressos antigos e incunábulos — SRU MODS XML + PDF direto).

use bibliotheca_core::volumes::extract_division_and_year;
use quick_xml::events::Event;
use quick_xml::Reader;
use reqwest::Client;

use crate::models::{DownloadMode, Result, SearchCandidate, SourceError, SourceKind};

const DEFAULT_BASE: &str = "https://www.e-rara.ch";

/// Busca edições históricas digitalizadas na plataforma e-rara.ch via SRU MODS XML.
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
    let max_rec = limit.clamp(1, 50);
    let url = format!(
        "{}/sru?version=1.1&operation=searchRetrieve&query={}&maximumRecords={max_rec}&recordSchema=mods",
        base_url.trim_end_matches('/'),
        urlencoding::encode(trimmed)
    );

    let resp = client
        .get(&url)
        .send()
        .await
        .map_err(|source| SourceError::http("e-rara", source))?;

    if !resp.status().is_success() {
        return Err(SourceError::Parse {
            source_name: "e-rara".into(),
            message: format!("Status HTTP {}", resp.status()),
        });
    }

    let body = resp
        .text()
        .await
        .map_err(|source| SourceError::http("e-rara", source))?;

    Ok(parse_erara_sru_xml(&body, base_url))
}

#[derive(Debug, Clone)]
struct XmlFrame {
    prefix: String,
    local: String,
    is_doi: bool,
    is_key_date: bool,
    is_place_text: bool,
}

fn split_qname(raw: &[u8]) -> (String, String) {
    let s = String::from_utf8_lossy(raw);
    match s.rsplit_once(':') {
        Some((p, l)) => (p.to_ascii_lowercase(), l.to_ascii_lowercase()),
        None => (String::new(), s.to_ascii_lowercase()),
    }
}

fn normalize_doi_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_string()
    } else if let Some(rest) = trimmed
        .strip_prefix("doi:")
        .or_else(|| trimmed.strip_prefix("DOI:"))
    {
        format!("https://doi.org/{}", rest.trim())
    } else {
        format!("https://doi.org/{trimmed}")
    }
}

/// Faz parsing seguro do SRU MODS XML + `<srw:extraRecordData>` (`vl:id`, `vl:prefix`).
pub fn parse_erara_sru_xml(xml: &str, base_url: &str) -> Vec<SearchCandidate> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);

    let mut results = Vec::new();
    let mut in_record = false;
    let mut tag_stack: Vec<XmlFrame> = Vec::new();

    let mut title = String::new();
    let mut authors = Vec::new();
    let mut name_part_buf = Vec::new();
    let mut date_str = String::new();
    let mut place = String::new();
    let mut lang: Option<String> = None;
    let mut doi: Option<String> = None;
    let mut vl_id: Option<String> = None;
    let mut vl_prefix: Option<String> = None;

    let mut buf = Vec::new();
    loop {
        buf.clear();
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let (prefix, local) = split_qname(e.name().as_ref());
                if local == "record" {
                    in_record = true;
                    tag_stack.clear();
                    title.clear();
                    authors.clear();
                    name_part_buf.clear();
                    date_str.clear();
                    place.clear();
                    lang = None;
                    doi = None;
                    vl_id = None;
                    vl_prefix = None;
                }
                if in_record {
                    let mut is_doi = false;
                    let mut is_key_date = false;
                    let mut is_place_text = false;
                    for attr in e.attributes().flatten() {
                        let (_, k) = split_qname(attr.key.as_ref());
                        let v = String::from_utf8_lossy(&attr.value).to_ascii_lowercase();
                        if local == "identifier" && k == "type" && v == "doi" {
                            is_doi = true;
                        }
                        if local == "dateissued" && k == "keydate" && v == "yes" {
                            is_key_date = true;
                        }
                        if local == "placeterm" && k == "type" && v == "text" {
                            is_place_text = true;
                        }
                    }
                    tag_stack.push(XmlFrame {
                        prefix,
                        local,
                        is_doi,
                        is_key_date,
                        is_place_text,
                    });
                }
            }
            Ok(Event::Text(t)) if in_record => {
                let Some(cur) = tag_stack.last() else {
                    continue;
                };
                let text = t.unescape().map(|s| s.into_owned()).unwrap_or_default();
                let text = text.trim().to_string();
                if text.is_empty() {
                    continue;
                }
                let parent_local = tag_stack
                    .len()
                    .checked_sub(2)
                    .and_then(|i| tag_stack.get(i))
                    .map(|f| f.local.as_str())
                    .unwrap_or("");
                let in_extra = tag_stack.iter().any(|f| f.local == "extrarecorddata");

                match (parent_local, cur.local.as_str()) {
                    ("titleinfo", "title") if title.is_empty() => title = text,
                    ("name", "displayform") if !authors.contains(&text) => authors.push(text),
                    ("name", "namepart") if authors.is_empty() => name_part_buf.push(text),
                    ("origininfo", "dateissued") if cur.is_key_date || date_str.is_empty() => {
                        date_str = text;
                    }
                    ("place", "placeterm") if cur.is_place_text && place.is_empty() => place = text,
                    ("language", "languageterm") if lang.is_none() => lang = Some(text),
                    ("mods", "identifier") if cur.is_doi && doi.is_none() => doi = Some(text),
                    _ if (cur.prefix == "vl" || in_extra)
                        && cur.local == "id"
                        && vl_id.is_none()
                        && text.chars().all(|c| c.is_ascii_alphanumeric()) =>
                    {
                        vl_id = Some(text);
                    }
                    _ if (cur.prefix == "vl" || in_extra)
                        && cur.local == "prefix"
                        && vl_prefix.is_none()
                        && text
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') =>
                    {
                        vl_prefix = Some(text);
                    }
                    _ => {}
                }
            }
            Ok(Event::End(e)) if in_record => {
                let (_, local) = split_qname(e.name().as_ref());
                if local == "name" && authors.is_empty() && !name_part_buf.is_empty() {
                    let joined = name_part_buf.join(" ");
                    if !joined.trim().is_empty() {
                        authors.push(joined);
                    }
                    name_part_buf.clear();
                }
                if let Some(pos) = tag_stack.iter().rposition(|f| f.local == local) {
                    tag_stack.truncate(pos);
                }
                if local == "record" {
                    in_record = false;
                    if let Some(id_val) = vl_id.clone().filter(|s| !s.is_empty()) {
                        let base = base_url.trim_end_matches('/');
                        let enc_id = urlencoding::encode(&id_val);
                        let pdf_url = format!("{base}/download/pdf/{enc_id}");
                        let viewer_url = if let Some(ref pfx) = vl_prefix {
                            format!(
                                "{base}/{}/content/titleinfo/{enc_id}",
                                urlencoding::encode(pfx)
                            )
                        } else if let Some(ref d) = doi {
                            normalize_doi_url(d)
                        } else {
                            format!("{base}/id/{enc_id}")
                        };
                        let (division, title_year) = extract_division_and_year(&title);
                        let (_, d_year) = extract_division_and_year(&date_str);
                        let edition_place = if place.is_empty() {
                            None
                        } else {
                            Some(place.trim_matches(|c| c == '[' || c == ']').to_string())
                        };
                        results.push(SearchCandidate {
                            source: SourceKind::ERara,
                            source_id: format!("erara:{id_val}"),
                            title: if title.is_empty() {
                                id_val.clone()
                            } else {
                                title.clone()
                            },
                            authors: authors.clone(),
                            year: d_year.or(title_year),
                            edition_or_place: edition_place,
                            language: lang.clone(),
                            page_count: None,
                            division,
                            download_mode: DownloadMode::DiretoLote,
                            pdf_url: Some(pdf_url),
                            viewer_url: Some(viewer_url),
                            public_domain: true,
                            confidence_score: 0.89,
                            alternate_links: doi
                                .as_ref()
                                .map(|d| vec![normalize_doi_url(d)])
                                .unwrap_or_default(),
                        });
                    }
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    results
}
