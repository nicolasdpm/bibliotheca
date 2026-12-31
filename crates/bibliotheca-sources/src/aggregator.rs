//! Motor agregador paralelo: busca inteligente em múltiplos repositórios (14 fontes),
//! seleção de consultas por perfil de acervo, ranqueamento por relevância acadêmica,
//! filtragem de ruído, deduplicação avançada (incluindo IDs do Internet Archive) e Gap Report.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use bibliotheca_core::onomastics::{normalize_latin_phonetic, normalize_text, ExpandedQuery};
use bibliotheca_core::volumes::{analyze_series_gaps, SeriesEntry};
use reqwest::Client;
use tokio::task::JoinSet;

use crate::models::{
    AggregatedSearchResult, DownloadMode, SearchCandidate, SearchOptions, SourceError, SourceKind,
    SourceStatus,
};
use crate::sources;

/// Constrói um cliente HTTP padrão educado (User-Agent claro + timeout).
pub fn build_http_client(timeout_secs: u64) -> Client {
    Client::builder()
        .user_agent(
            "Bibliotheca/0.2 (+https://github.com/nicolasdpm/bibliotheca; academic-research)",
        )
        .timeout(Duration::from_secs(timeout_secs))
        .build()
        .expect("Falha ao inicializar cliente HTTP TLS")
}

/// Busca paralela retrocompatível (cria `ExpandedQuery` sintético a partir de `expanded_queries`).
pub async fn search_all(
    client: &Client,
    original_query: &str,
    expanded_queries: &[String],
    options: &SearchOptions,
) -> AggregatedSearchResult {
    let queries = if expanded_queries.is_empty() {
        vec![original_query.trim().to_string()]
    } else {
        expanded_queries.to_vec()
    };
    let synthetic = ExpandedQuery {
        original: original_query.trim().to_string(),
        canonical_author: None,
        school: None,
        suggested_folder: None,
        author_variants: queries.clone(),
        work_terms: original_query.trim().to_string(),
        known_works: Vec::new(),
        search_queries: queries.clone(),
        international_queries: queries,
    };
    search_all_smart(client, &synthetic, options).await
}

/// Busca paralela inteligente orientada por `ExpandedQuery` (roteamento de consultas por fonte,
/// pontuação real de relevância, filtro de ruído e deduplicação por assinatura + ID IA).
pub async fn search_all_smart(
    client: &Client,
    expanded: &ExpandedQuery,
    options: &SearchOptions,
) -> AggregatedSearchResult {
    let balanced_queries: Vec<String> = if expanded.search_queries.is_empty() {
        vec![expanded.original.trim().to_string()]
    } else {
        expanded.search_queries.iter().take(4).cloned().collect()
    };
    let intl_queries: Vec<String> = if expanded.international_queries.is_empty() {
        balanced_queries.clone()
    } else {
        expanded
            .international_queries
            .iter()
            .take(4)
            .cloned()
            .collect()
    };

    let mut join_set = JoinSet::new();

    for source in &options.sources {
        let src = *source;
        let cli = client.clone();
        let limit = options.limit_per_source;
        let qlist = match src {
            SourceKind::ERara
            | SourceKind::Mdz
            | SourceKind::Gallica
            | SourceKind::InternetArchive => intl_queries.clone(),
            _ => balanced_queries.clone(),
        };
        let gb_key = options.google_books_api_key.clone();
        let eu_key = options.europeana_api_key.clone();
        let dpla_key = options.dpla_api_key.clone();

        join_set.spawn(async move {
            let mut collected = Vec::new();
            let mut last_err: Option<String> = None;

            for q in &qlist {
                let res = match src {
                    SourceKind::InternetArchive => {
                        sources::internet_archive::search(&cli, q, limit).await
                    }
                    SourceKind::Gallica => sources::gallica::search(&cli, q, limit).await,
                    SourceKind::Mdz => sources::mdz::search(&cli, q, limit).await,
                    SourceKind::ERara => sources::e_rara::search(&cli, q, limit).await,
                    SourceKind::GoogleBooks => {
                        sources::google_books::search(&cli, q, limit, gb_key.as_deref()).await
                    }
                    SourceKind::OpenLibrary => {
                        sources::crossref::search_open_library(&cli, q, limit).await
                    }
                    SourceKind::Prdl => sources::crossref::search_prdl(&cli, q, limit).await,
                    SourceKind::HathiTrust => {
                        sources::crossref::search_hathitrust(&cli, q, limit).await
                    }
                    SourceKind::Hal => sources::hal::search(&cli, q, limit).await,
                    SourceKind::OpenAlex => sources::openalex::search(&cli, q, limit).await,
                    SourceKind::Zenodo => sources::zenodo::search(&cli, q, limit).await,
                    SourceKind::Wikisource => sources::wikisource::search(&cli, q, limit).await,
                    SourceKind::Europeana => {
                        sources::heritage::search_europeana(&cli, q, limit, eu_key.as_deref()).await
                    }
                    SourceKind::Dpla => {
                        sources::heritage::search_dpla(&cli, q, limit, dpla_key.as_deref()).await
                    }
                };

                match res {
                    Ok(mut items) => {
                        collected.append(&mut items);
                        // Fontes de referência cruzada precisam apenas da 1ª consulta;
                        // outras fontes param cedo somente se já atingiram o limite.
                        if matches!(src, SourceKind::Prdl | SourceKind::HathiTrust)
                            || (matches!(
                                src,
                                SourceKind::Wikisource
                                    | SourceKind::OpenAlex
                                    | SourceKind::Zenodo
                                    | SourceKind::Hal
                            ) && collected.len() >= limit)
                        {
                            break;
                        }
                    }
                    Err(SourceError::MissingApiKey(name)) => {
                        return (
                            SourceStatus {
                                source: src,
                                ok: false,
                                count: 0,
                                message: Some(format!("Chave de API não configurada para {name}.")),
                            },
                            Vec::new(),
                        );
                    }
                    Err(e) => {
                        last_err = Some(e.to_string());
                    }
                }
            }

            let status = if collected.is_empty() && last_err.is_some() {
                SourceStatus {
                    source: src,
                    ok: false,
                    count: 0,
                    message: last_err,
                }
            } else {
                SourceStatus {
                    source: src,
                    ok: true,
                    count: collected.len(),
                    message: last_err,
                }
            };
            (status, collected)
        });
    }

    let mut all_candidates = Vec::new();
    let mut statuses = Vec::new();
    while let Some(joined) = join_set.join_next().await {
        match joined {
            Ok((st, mut items)) => {
                statuses.push(st);
                all_candidates.append(&mut items);
            }
            Err(join_err) => {
                statuses.push(SourceStatus {
                    source: SourceKind::InternetArchive,
                    ok: false,
                    count: 0,
                    message: Some(format!("Falha interna na tarefa de busca: {join_err}")),
                });
            }
        }
    }
    statuses.sort_by_key(|s| s.source.short_code());

    // Filtros solicitados pelo usuário
    let lang_filter = options
        .language_filter
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase);

    all_candidates.retain(|c| {
        if options.only_direct_pdf && c.download_mode != DownloadMode::DiretoLote {
            return false;
        }
        if let Some(ymin) = options.year_min {
            if c.year.is_some_and(|y| y < ymin) {
                return false;
            }
        }
        if let Some(ymax) = options.year_max {
            if c.year.is_some_and(|y| y > ymax) {
                return false;
            }
        }
        if let Some(ref lf) = lang_filter {
            if let Some(ref cl) = c.language {
                if !languages_match(lf, cl) {
                    return false;
                }
            } else {
                return false;
            }
        }
        true
    });

    // Calcula relevância real para todos os candidatos antes de filtrar ruído e deduplicar
    for cand in &mut all_candidates {
        if cand.download_mode != DownloadMode::ReferenciaCruzada {
            cand.confidence_score = compute_relevance_score(cand, expanded);
        }
    }

    // Filtro de ruído inteligente: se há candidatos fortes, descarta lixo muito fraco
    let has_strong = all_candidates
        .iter()
        .any(|c| c.download_mode != DownloadMode::ReferenciaCruzada && c.confidence_score >= 0.55);
    if has_strong {
        all_candidates.retain(|c| {
            c.download_mode == DownloadMode::ReferenciaCruzada || c.confidence_score >= 0.28
        });
    }

    // Deduplicação inteligente mantendo o melhor modo de download e preservando links alternativos
    let deduped = deduplicate_and_rank(all_candidates);

    // Gap Report automático para séries multivolume detectadas
    let series_entries: Vec<SeriesEntry> = deduped
        .iter()
        .filter(|c| c.division.primary_number().is_some())
        .map(|c| {
            let base_title = strip_volume_suffix(&c.title);
            let group_author = expanded
                .canonical_author
                .as_deref()
                .unwrap_or_else(|| c.primary_author());
            let series_key = format!(
                "{}::{}",
                normalize_text(group_author),
                normalize_text(&base_title)
            );
            SeriesEntry {
                series_key,
                author: group_author.to_string(),
                work_title: base_title,
                division: c.division.clone(),
                label: format!("{} ({})", c.title, c.source.label_pt()),
            }
        })
        .collect();
    let gap_reports = analyze_series_gaps(&series_entries);

    let mut executed_queries = balanced_queries;
    for iq in intl_queries {
        if !executed_queries.contains(&iq) {
            executed_queries.push(iq);
        }
    }

    AggregatedSearchResult {
        query: expanded.original.clone(),
        executed_queries,
        candidates: deduped,
        source_statuses: statuses,
        gap_reports,
    }
}

fn canonical_lang(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "pt" | "por" | "portuguese" | "portugues" | "pt-br" => "pt".into(),
        "la" | "lat" | "latin" | "latim" => "la".into(),
        "fr" | "fre" | "fra" | "french" | "frances" => "fr".into(),
        "de" | "ger" | "deu" | "german" | "alemao" => "de".into(),
        "en" | "eng" | "english" | "ingles" => "en".into(),
        "el" | "gre" | "ell" | "greek" | "grego" => "el".into(),
        "es" | "spa" | "spanish" | "espanhol" => "es".into(),
        "it" | "ita" | "italian" | "italiano" => "it".into(),
        other => other.chars().take(2).collect(),
    }
}

fn languages_match(filter: &str, candidate_lang: &str) -> bool {
    canonical_lang(filter) == canonical_lang(candidate_lang)
}

/// Calcula score de relevância acadêmica (`0.0..=1.0`) para ranqueamento sem IA.
pub fn compute_relevance_score(candidate: &SearchCandidate, expanded: &ExpandedQuery) -> f32 {
    let mut score: f32 = 0.0;

    let norm_title = normalize_latin_phonetic(&candidate.title);
    let padded_title = format!(" {norm_title} ");
    let per_author_padded: Vec<String> = candidate
        .authors
        .iter()
        .flat_map(|a| a.split(';'))
        .map(|a| format!(" {} ", normalize_latin_phonetic(a)))
        .filter(|s| s.trim().len() >= 2)
        .collect();

    // Prepara frases completas do autor (canônico + variantes)
    let mut author_phrases: Vec<String> = Vec::new();
    if let Some(ref c) = expanded.canonical_author {
        author_phrases.push(normalize_latin_phonetic(c));
    }
    for v in &expanded.author_variants {
        let nv = normalize_latin_phonetic(v);
        if nv.len() >= 4 && !author_phrases.contains(&nv) {
            author_phrases.push(nv);
        }
    }

    // Verifica CADA autor individualmente (evita que "Mário", "Ferreira" e "Santos" casem em coautores distintos!).
    let is_mass_collection = per_author_padded.len() > 6;
    let canon_first_opt: Option<String> = expanded.canonical_author.as_deref().and_then(|canon| {
        let nc = normalize_latin_phonetic(canon);
        let words: Vec<&str> = nc.split_whitespace().collect();
        if words.len() >= 2 && words[0].len() >= 4 {
            Some(words[0].to_string())
        } else {
            None
        }
    });

    let author_in_authors_full = per_author_padded.iter().any(|pa| {
        author_phrases.iter().any(|p| {
            p.len() >= 4 && p.split_whitespace().count() >= 2 && pa.contains(&format!(" {p} "))
        })
    });
    let author_exact_single_word = !is_mass_collection
        && per_author_padded.iter().any(|pa| {
            author_phrases.iter().any(|p| {
                p.len() >= 5 && p.split_whitespace().count() == 1 && pa.contains(&format!(" {p} "))
            })
        });
    let author_surname_only_in_author = !author_in_authors_full
        && !author_exact_single_word
        && per_author_padded.iter().any(|pa| {
            author_phrases.iter().any(|p| {
                let last = p.split_whitespace().last().unwrap_or("");
                last.len() >= 5 && pa.contains(&format!(" {last} "))
            })
        });

    let first_name_ok_in_same_author = match &canon_first_opt {
        Some(first) => per_author_padded.iter().any(|pa| {
            pa.contains(&format!(" {first} "))
                && author_phrases.iter().any(|p| {
                    let last = p.split_whitespace().last().unwrap_or("");
                    last.len() >= 5 && pa.contains(&format!(" {last} "))
                })
        }),
        None => true,
    };

    let author_in_authors = author_in_authors_full
        || (canon_first_opt.is_none() && author_exact_single_word)
        || (!is_mass_collection && author_surname_only_in_author && first_name_ok_in_same_author);
    let author_wrong_homonym =
        !author_in_authors && author_surname_only_in_author && !first_name_ok_in_same_author;

    let author_in_title = author_phrases.iter().any(|p| {
        if p.len() < 4 {
            return false;
        }
        if p.split_whitespace().count() >= 2 && padded_title.contains(&format!(" {p} ")) {
            return true;
        }
        if p.split_whitespace().count() == 1
            && canon_first_opt.is_none()
            && padded_title.contains(&format!(" {p} "))
        {
            return true;
        }
        let last = p.split_whitespace().last().unwrap_or("");
        last.len() >= 5
            && canon_first_opt
                .as_deref()
                .is_some_and(|f| padded_title.contains(&format!(" {f} ")))
            && padded_title.contains(&format!(" {last} "))
    });

    if author_in_authors {
        score += 0.40;
    } else if author_in_title {
        score += 0.28;
    } else if author_wrong_homonym {
        // Penaliza fortemente homônimos de primeiro nome diferente (ex.: "Enrique Zumel" vs "Francisco Zumel").
        score -= 0.30;
    }

    // Penaliza coletâneas gigantes quando não há match exato do nome completo do filósofo.
    if is_mass_collection && !author_in_authors_full {
        score -= 0.25;
    }

    // Penaliza ruído científico/biológico óbvio em consultas de autores filosóficos conhecidos.
    if expanded.canonical_author.is_some() {
        const OFF_DOMAIN_NOISE: &[&str] = &[
            "lepidopleurus",
            "mollusc",
            "microplastic",
            "microplastico",
            "petroleo",
            "combustive",
            "dark matter",
            "mockingbird",
            "ornitholog",
            "fluid data",
            "reshaping",
        ];
        if OFF_DOMAIN_NOISE.iter().any(|n| norm_title.contains(n)) {
            score -= 0.45;
        }
    }

    // Match de termos da obra (exclui termos que já pertencem ao autor para evitar contagem dupla).
    let work_norm = normalize_latin_phonetic(&expanded.work_terms);
    let work_tokens: Vec<&str> = work_norm
        .split_whitespace()
        .filter(|t| {
            t.len() >= 3
                && !matches!(
                    *t,
                    "the"
                        | "and"
                        | "dos"
                        | "das"
                        | "del"
                        | "der"
                        | "die"
                        | "les"
                        | "des"
                        | "von"
                        | "van"
                        | "una"
                        | "uno"
                        | "sur"
                        | "par"
                        | "por"
                        | "com"
                        | "for"
                        | "with"
                        | "qua"
                        | "que"
                        | "qui"
                        | "cum"
                        | "pro"
                        | "sed"
                )
                && !author_phrases
                    .iter()
                    .any(|ap| format!(" {ap} ").contains(&format!(" {t} ")))
        })
        .collect();
    let mut work_matched = false;
    if !work_tokens.is_empty() {
        let hits = work_tokens
            .iter()
            .filter(|tok| padded_title.contains(&format!(" {tok} ")))
            .count();
        if hits > 0 {
            work_matched = true;
            let ratio = hits as f32 / work_tokens.len() as f32;
            score += 0.30 * ratio;
        }
    }

    // Penalidade severa se não há match nem de autor nem de obra
    if !author_in_authors && !author_in_title && !work_matched {
        score -= 0.35;
    }

    // Obras conhecidas do autor ou marcadores de edição acadêmica (com fronteira de palavra).
    let known_hit = expanded.known_works.iter().any(|w| {
        let nw = normalize_latin_phonetic(w);
        nw.len() >= 6 && padded_title.contains(&format!(" {nw} "))
    });
    const ACADEMIC_MARKERS: &[&str] = &[
        "opera omnia",
        "opera",
        "commentaria",
        "commentarii",
        "summa",
        "disputationes",
        "tractatus",
        "tomus",
        "volumen",
        "editio",
        "quaestiones",
        "complete works",
        "obras completas",
        "sammtliche",
        "samtliche",
    ];
    if known_hit
        || ACADEMIC_MARKERS
            .iter()
            .any(|m| padded_title.contains(&format!(" {m} ")))
    {
        score += 0.10;
    }

    // Completude bibliográfica
    if let Some(y) = candidate.year {
        score += 0.04;
        if y <= 1929 {
            score += 0.04;
        }
    }
    if let Some(pages) = candidate.page_count {
        if pages >= 40 {
            score += 0.05;
        } else if pages < 12 {
            score -= 0.08;
        }
    }
    if candidate.division.primary_number().is_some() {
        score += 0.04;
    }
    if candidate
        .edition_or_place
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty())
    {
        score += 0.03;
    }

    // Modo de acesso
    score += match candidate.download_mode {
        DownloadMode::DiretoLote => 0.12,
        DownloadMode::AssistidoNavegador => 0.06,
        DownloadMode::ReferenciaCruzada => 0.0,
    };
    if candidate.public_domain {
        score += 0.04;
    }

    let clamped = score.clamp(0.0, 1.0);
    (clamped * 100.0).round() / 100.0
}

fn candidate_rank(c: &SearchCandidate) -> (u8, u32, u8) {
    let mode_score = match c.download_mode {
        DownloadMode::DiretoLote => 3,
        DownloadMode::AssistidoNavegador => 2,
        DownloadMode::ReferenciaCruzada => 1,
    };
    let conf = (c.confidence_score * 1000.0) as u32;
    let pd_score = u8::from(c.public_domain);
    (mode_score, conf, pd_score)
}

fn strip_volume_suffix(title: &str) -> String {
    let norm = normalize_text(title);
    for marker in [
        " tom ", " tomus ", " tomo ", " vol ", " volume ", " band ", " bd ",
    ] {
        if let Some((head, _)) = norm.split_once(marker) {
            if head.len() >= 6 {
                return head.trim().to_string();
            }
        }
    }
    norm
}

fn extract_ia_id_from_url(url: &str) -> Option<String> {
    let rest = url.split("archive.org/download/").nth(1)?;
    let id = rest.split('/').next()?;
    if id.is_empty() {
        None
    } else {
        Some(id.to_ascii_lowercase())
    }
}

/// Remove duplicatas exatas entre fontes (por assinatura normalizada, ID do Internet Archive
/// ou título+ano com autor coincidente), preservando links alternativos e ordenando por relevância.
pub fn deduplicate_and_rank(mut items: Vec<SearchCandidate>) -> Vec<SearchCandidate> {
    items.sort_by_key(|a| std::cmp::Reverse(candidate_rank(a)));

    let mut seen_ids = HashSet::new();
    let mut seen_portal_refs: HashSet<SourceKind> = HashSet::new();
    let mut index_by_sig: HashMap<String, usize> = HashMap::new();
    let mut index_by_title_year: HashMap<String, usize> = HashMap::new();
    let mut index_by_ia: HashMap<String, usize> = HashMap::new();
    let mut out: Vec<SearchCandidate> = Vec::new();

    for item in items {
        if !seen_ids.insert(item.source_id.clone()) {
            continue;
        }
        // Deduplica links genéricos `"Consultar '...' no portal"` (no máx. 1 por fonte).
        if item.download_mode == DownloadMode::ReferenciaCruzada
            && item.source_id.contains(":query:")
        {
            if !seen_portal_refs.insert(item.source) {
                continue;
            }
            out.push(item);
            continue;
        }

        let ia_id = item.pdf_url.as_deref().and_then(extract_ia_id_from_url);

        // Unifica o mesmo item hospedado no Internet Archive retornado por IA, Open Library ou MDZ
        if let Some(ref id) = ia_id {
            if let Some(&existing_idx) = index_by_ia.get(id) {
                merge_alternate_link(&mut out[existing_idx], &item);
                continue;
            }
        }

        let norm_title = normalize_text(&item.title);
        let sig = format!(
            "{}|{}|{}|{}",
            norm_title,
            item.year.unwrap_or(0),
            item.division.format_code(),
            normalize_text(item.primary_author())
        );
        let title_year_sig = if norm_title.len() >= 14 && item.year.is_some() {
            Some(format!(
                "{}|{}|{}",
                norm_title,
                item.year.unwrap_or(0),
                item.division.format_code()
            ))
        } else {
            None
        };

        // Não funde entradas de referência cruzada nem registros sem autor E sem ano.
        let can_merge_by_sig = item.download_mode != DownloadMode::ReferenciaCruzada
            && (item.year.is_some() || !item.authors.is_empty());
        if can_merge_by_sig {
            if let Some(&existing_idx) = index_by_sig.get(&sig) {
                merge_alternate_link(&mut out[existing_idx], &item);
                continue;
            }
            if let Some(ref tys) = title_year_sig {
                if let Some(&existing_idx) = index_by_title_year.get(tys) {
                    merge_alternate_link(&mut out[existing_idx], &item);
                    continue;
                }
            }
            if let Some(ref id) = ia_id {
                index_by_ia.insert(id.clone(), out.len());
            }
            if let Some(tys) = title_year_sig {
                index_by_title_year.insert(tys, out.len());
            }
            index_by_sig.insert(sig, out.len());
        } else if let Some(ref id) = ia_id {
            index_by_ia.insert(id.clone(), out.len());
        }
        out.push(item);
    }
    out
}

fn merge_alternate_link(target: &mut SearchCandidate, dup: &SearchCandidate) {
    if let Some(link) = dup.viewer_url.as_ref().or(dup.pdf_url.as_ref()) {
        if !target.alternate_links.contains(link) && target.viewer_url.as_ref() != Some(link) {
            target.alternate_links.push(link.clone());
        }
    }
    for alt in &dup.alternate_links {
        if !target.alternate_links.contains(alt) {
            target.alternate_links.push(alt.clone());
        }
    }
}
