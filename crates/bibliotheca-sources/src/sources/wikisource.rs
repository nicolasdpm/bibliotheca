//! Conector **Wikisource** (`la`, `pt`, `fr`, `en`) — exportação oficial em PDF via Wikimedia WS Export.

use bibliotheca_core::volumes::extract_division_and_year;
use reqwest::Client;
use serde::Deserialize;
use tokio::task::JoinSet;

use crate::models::{DownloadMode, Result, SearchCandidate, SourceError, SourceKind};

const LANGS: &[&str] = &["la", "pt", "fr", "en"];

#[derive(Debug, Deserialize)]
struct WsResp {
    query: Option<WsQuery>,
}

#[derive(Debug, Deserialize)]
struct WsQuery {
    #[serde(default)]
    search: Vec<WsItem>,
}

#[derive(Debug, Deserialize)]
struct WsItem {
    pageid: u64,
    title: String,
    #[serde(default)]
    size: u64,
}

/// Busca textos clássicos em domínio público no Wikisource (LA/PT/FR/EN) com link direto PDF,
/// cadência educada (evita HTTP 429 da Wikimedia) e interleaving round-robin entre idiomas.
pub async fn search(client: &Client, query: &str, limit: usize) -> Result<Vec<SearchCandidate>> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let per_lang = (limit / 2).clamp(2, 6);
    let mut buckets: std::collections::HashMap<&'static str, Vec<SearchCandidate>> =
        std::collections::HashMap::new();
    let mut last_err = None;

    // Consulta em pares (máx. 2 em paralelo) com pequeno intervalo para evitar 429.
    for pair in LANGS.chunks(2) {
        let mut set = JoinSet::new();
        for &lang in pair {
            let cli = client.clone();
            let q = trimmed.to_string();
            set.spawn(async move {
                let base = format!("https://{lang}.wikisource.org");
                (
                    lang,
                    search_lang_with_base(&cli, &base, lang, &q, per_lang).await,
                )
            });
        }
        while let Some(res) = set.join_next().await {
            match res {
                Ok((lang, Ok(items))) => {
                    buckets.insert(lang, items);
                }
                Ok((_, Err(e))) => last_err = Some(e),
                Err(_) => {}
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(180)).await;
    }

    let mut out = Vec::new();
    let max_total = limit.max(4);
    for round in 0..per_lang {
        for &lang in LANGS {
            if let Some(item) = buckets.get(lang).and_then(|v| v.get(round)) {
                out.push(item.clone());
                if out.len() >= max_total {
                    return Ok(out);
                }
            }
        }
    }
    if out.is_empty() {
        if let Some(e) = last_err {
            return Err(e);
        }
    }
    Ok(out)
}

pub async fn search_lang_with_base(
    client: &Client,
    base_url: &str,
    lang: &str,
    query: &str,
    limit: usize,
) -> Result<Vec<SearchCandidate>> {
    let url = format!(
        "{}/w/api.php?action=query&list=search&srsearch={}&srlimit={limit}&format=json",
        base_url.trim_end_matches('/'),
        urlencoding::encode(query.trim())
    );
    let resp = {
        let first = client
            .get(&url)
            .send()
            .await
            .map_err(|source| SourceError::http(format!("Wikisource ({lang})"), source))?;
        if first.status().as_u16() == 429 {
            tokio::time::sleep(std::time::Duration::from_millis(900)).await;
            client
                .get(&url)
                .send()
                .await
                .map_err(|source| SourceError::http(format!("Wikisource ({lang})"), source))?
        } else {
            first
        }
    };
    if !resp.status().is_success() {
        return Err(SourceError::Parse {
            source_name: format!("Wikisource ({lang})"),
            message: format!("Status HTTP {}", resp.status()),
        });
    }
    let payload: WsResp = resp.json().await.map_err(|e| SourceError::Parse {
        source_name: format!("Wikisource ({lang})"),
        message: e.to_string(),
    })?;

    let items = payload.query.map(|q| q.search).unwrap_or_default();
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        if item.size < 800 {
            continue;
        }
        let (division, year) = extract_division_and_year(&item.title);
        let page_encoded = urlencoding::encode(&item.title);
        let pdf_url =
            format!("https://ws-export.wmcloud.org/?format=pdf&lang={lang}&page={page_encoded}");
        let encoded_path = item
            .title
            .replace(' ', "_")
            .split('/')
            .map(|seg| urlencoding::encode(seg).into_owned())
            .collect::<Vec<_>>()
            .join("/");
        let viewer_url = format!("{}/wiki/{encoded_path}", base_url.trim_end_matches('/'));

        out.push(SearchCandidate {
            source: SourceKind::Wikisource,
            source_id: format!("ws:{lang}:{}", item.pageid),
            title: item.title,
            authors: Vec::new(),
            year,
            edition_or_place: Some(format!("Wikisource ({lang})")),
            language: Some(lang.to_string()),
            page_count: None,
            division,
            download_mode: DownloadMode::DiretoLote,
            pdf_url: Some(pdf_url),
            viewer_url: Some(viewer_url),
            public_domain: true,
            confidence_score: 0.72,
            alternate_links: Vec::new(),
        });
    }
    Ok(out)
}
