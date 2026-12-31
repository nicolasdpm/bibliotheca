//! Dicionário onomástico e expansor ortográfico filosófico multilíngue.
//! Inclui normalização latina/fonética, remoção de honoríficos, tolerância a
//! pequenos erros de digitação (Levenshtein <= 1) e busca reversa por título de obra.

use std::collections::HashSet;
use std::path::Path;

use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;

use crate::error::Result;

/// Base embutida com mais de 500 autores filosóficos.
const EMBEDDED_ONOMASTICS_TOML: &str = include_str!("../data/onomastics.toml");

/// Registro onomástico de um autor filosófico.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AuthorEntry {
    pub canonical: String,
    pub school: String,
    pub folder: String,
    #[serde(default)]
    pub variants: Vec<String>,
    #[serde(default)]
    pub works: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct OnomasticsFile {
    #[serde(default)]
    authors: Vec<AuthorEntry>,
}

/// Resultado da expansão inteligente de uma consulta digitada pelo usuário.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExpandedQuery {
    pub original: String,
    pub canonical_author: Option<String>,
    pub school: Option<String>,
    pub suggested_folder: Option<String>,
    /// Variantes ortográficas/latinas/vernáculas descobertas (ativáveis como chips na UI).
    pub author_variants: Vec<String>,
    /// Termos restantes que não pertencem ao nome do autor (ex.: título da obra).
    pub work_terms: String,
    /// Obras principais conhecidas do autor (atalho informativo).
    pub known_works: Vec<String>,
    /// Consultas equilibradas prontas para envio paralelo aos repositórios.
    pub search_queries: Vec<String>,
    /// Consultas priorizando formas latinas/internacionais para acervos europeus históricos.
    #[serde(default)]
    pub international_queries: Vec<String>,
}

/// Motor local de expansão onomástica (zero IA, determinístico e extensível).
#[derive(Debug, Clone)]
pub struct OnomasticsEngine {
    entries: Vec<AuthorEntry>,
}

/// Remove acentos/diacríticos, normaliza espaços e converte para minúsculas.
pub fn normalize_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut last_space = true;
    for ch in input.nfd() {
        if ch.is_ascii_alphanumeric() || ch.is_alphabetic() {
            for lc in ch.to_lowercase() {
                out.push(lc);
            }
            last_space = false;
        } else if (ch.is_whitespace()
            || matches!(
                ch,
                '-' | '_' | ',' | '.' | ';' | ':' | '(' | ')' | '\'' | '’'
            ))
            && !last_space
        {
            out.push(' ');
            last_space = true;
        }
    }
    out.trim().to_string()
}

/// Normalização fonética/latina auxiliar para casar grafias como
/// `Aegidius`~`Egidius`, `Boethius`~`Boetius`, `Philosophia`~`Filosofia`, `Syrianus`~`Sirianus`.
pub fn normalize_latin_phonetic(input: &str) -> String {
    let lig = input.replace(['æ', 'Æ'], "ae").replace(['œ', 'Œ'], "oe");
    let base = normalize_text(&lig);
    let collapsed = base
        .replace("ae", "e")
        .replace("oe", "e")
        .replace("ph", "f")
        .replace("th", "t")
        .replace('y', "i");

    strip_leading_honorifics(&collapsed)
}

fn strip_leading_honorifics(input: &str) -> String {
    const HONORIFICS: &[&str] = &[
        "santo", "sao", "santa", "beato", "beata", "frei", "dom", "padre", "fr", "saint",
        "sanctus", "san", "st", "cardeal", "papa",
    ];
    let mut words: Vec<&str> = input.split_whitespace().collect();
    while words.len() > 1 && HONORIFICS.contains(&words[0]) {
        words.remove(0);
    }
    words.join(" ")
}

/// Distância de Levenshtein rápida (abortando cedo quando > `max_dist`).
fn levenshtein_within(a: &str, b: &str, max_dist: usize) -> bool {
    let ac: Vec<char> = a.chars().collect();
    let bc: Vec<char> = b.chars().collect();
    if ac.len().abs_diff(bc.len()) > max_dist {
        return false;
    }
    let mut prev: Vec<usize> = (0..=bc.len()).collect();
    let mut curr = vec![0usize; bc.len() + 1];
    for (i, ca) in ac.iter().enumerate() {
        curr[0] = i + 1;
        let mut row_min = curr[0];
        for (j, cb) in bc.iter().enumerate() {
            let cost = usize::from(ca != cb);
            curr[j + 1] = (prev[j + 1] + 1).min(curr[j] + 1).min(prev[j] + cost);
            row_min = row_min.min(curr[j + 1]);
        }
        if row_min > max_dist {
            return false;
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[bc.len()] <= max_dist
}

/// Verifica se uma variante parece estar em forma latina/internacional real.
fn looks_international(variant: &str) -> bool {
    if !variant.is_ascii() {
        return false;
    }
    let v = normalize_text(variant);
    let words: Vec<&str> = v.split_whitespace().collect();
    if words.is_empty() {
        return false;
    }
    const LATIN_SUFFIXES: &[&str] = &["us", "ius", "aeus", "icus", "ensis", "orum", "arum"];
    const INTL_PREPS: &[&str] = &["von", "van", "of", "ab", "ex"];
    let last = words[words.len() - 1];
    if last.len() >= 5 && LATIN_SUFFIXES.iter().any(|s| last.ends_with(s)) {
        return true;
    }
    if words.len() >= 2 && words.iter().any(|w| INTL_PREPS.contains(w)) {
        return true;
    }
    if words.len() >= 3 && words.contains(&"de") && last.ends_with('i') {
        return true;
    }
    false
}

impl OnomasticsEngine {
    /// Carrega apenas a base embutida.
    pub fn embedded() -> Self {
        let parsed: OnomasticsFile = toml::from_str(EMBEDDED_ONOMASTICS_TOML)
            .expect("onomastics.toml embutido deve ser válido");
        Self {
            entries: parsed.authors,
        }
    }

    /// Carrega a base embutida e mescla um arquivo customizado opcional do usuário.
    pub fn load_with_custom(custom_path: Option<&Path>) -> Result<Self> {
        let mut engine = Self::embedded();
        if let Some(path) = custom_path {
            if path.exists() {
                let raw = std::fs::read_to_string(path).map_err(|source| {
                    crate::error::CoreError::Io {
                        path: path.to_path_buf(),
                        source,
                    }
                })?;
                engine.merge_toml_str(&raw)?;
            }
        }
        Ok(engine)
    }

    /// Mescla entradas adicionais a partir de uma string TOML.
    pub fn merge_toml_str(&mut self, raw_toml: &str) -> Result<usize> {
        let parsed: OnomasticsFile = toml::from_str(raw_toml)?;
        let added = parsed.authors.len();
        for custom in parsed.authors {
            let norm_c = normalize_text(&custom.canonical);
            if let Some(existing) = self
                .entries
                .iter_mut()
                .find(|e| normalize_text(&e.canonical) == norm_c)
            {
                existing.school = custom.school;
                existing.folder = custom.folder;
                for v in custom.variants {
                    if !existing
                        .variants
                        .iter()
                        .any(|ev| normalize_text(ev) == normalize_text(&v))
                    {
                        existing.variants.push(v);
                    }
                }
                for w in custom.works {
                    if !existing
                        .works
                        .iter()
                        .any(|ew| normalize_text(ew) == normalize_text(&w))
                    {
                        existing.works.push(w);
                    }
                }
            } else {
                self.entries.push(custom);
            }
        }
        Ok(added)
    }

    /// Quantidade total de autores carregados.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Lista todas as entradas onomásticas.
    pub fn entries(&self) -> &[AuthorEntry] {
        &self.entries
    }

    /// Procura a melhor correspondência de autor para um texto arbitrário (nome, título ou caminho).
    pub fn match_author(&self, text: &str) -> Option<(&AuthorEntry, String)> {
        let norm_input = normalize_text(text);
        if norm_input.is_empty() {
            return None;
        }
        let phon_input = normalize_latin_phonetic(text);
        let padded_input = format!(" {norm_input} ");
        let padded_phon = format!(" {phon_input} ");

        let mut best: Option<(usize, &AuthorEntry, String)> = None;

        for entry in &self.entries {
            let mut candidates: Vec<&str> = Vec::with_capacity(entry.variants.len() + 1);
            candidates.push(&entry.canonical);
            for v in &entry.variants {
                candidates.push(v.as_str());
            }

            for cand in candidates {
                let norm_cand = normalize_text(cand);
                if norm_cand.len() < 3 {
                    continue;
                }
                let exact = norm_input == norm_cand;
                let bounded_hit = padded_input.contains(&format!(" {norm_cand} "));
                let phon_cand = normalize_latin_phonetic(cand);
                let phon_exact = !phon_cand.is_empty() && phon_input == phon_cand;
                let phon_bounded =
                    phon_cand.len() >= 4 && padded_phon.contains(&format!(" {phon_cand} "));

                if exact || bounded_hit || phon_exact || phon_bounded {
                    let score = if exact {
                        norm_cand.len() + 2000
                    } else if phon_exact {
                        phon_cand.len() + 1500
                    } else if bounded_hit {
                        norm_cand.len() + 500
                    } else {
                        phon_cand.len()
                    };
                    let replace = match best {
                        Some((best_score, _, _)) => score > best_score,
                        None => true,
                    };
                    if replace {
                        best = Some((score, entry, cand.to_string()));
                    }
                }
            }
        }

        if best.is_some() {
            return best.map(|(_, entry, matched)| (entry, matched));
        }

        // Fallback: tolerância a pequeno erro de digitação (Levenshtein <= 1 em tokens >= 6 chars)
        let input_tokens: Vec<&str> = phon_input.split_whitespace().collect();
        if input_tokens.is_empty() || input_tokens.len() > 4 {
            return None;
        }
        let mut fuzzy_best: Option<(usize, &AuthorEntry, String)> = None;
        for entry in &self.entries {
            for cand in std::iter::once(entry.canonical.as_str())
                .chain(entry.variants.iter().map(String::as_str))
            {
                let phon_cand = normalize_latin_phonetic(cand);
                let cand_tokens: Vec<&str> = phon_cand.split_whitespace().collect();
                // Compara frase inteira curta (1 token) sem falsos positivos em consultas multi-palavra.
                if cand_tokens.len() == 1
                    && input_tokens.len() == 1
                    && phon_cand.len() >= 6
                    && input_tokens[0].len() >= 6
                    && levenshtein_within(input_tokens[0], &phon_cand, 1)
                {
                    let score = phon_cand.len();
                    if fuzzy_best.as_ref().is_none_or(|(b, _, _)| score > *b) {
                        fuzzy_best = Some((score, entry, cand.to_string()));
                    }
                } else if cand_tokens.len() == input_tokens.len() && phon_cand.len() >= 8 {
                    let all_close = cand_tokens.iter().zip(input_tokens.iter()).all(|(c, i)| {
                        c == i || (c.len() >= 6 && i.len() >= 6 && levenshtein_within(i, c, 1))
                    });
                    if all_close {
                        let score = phon_cand.len() + 50;
                        if fuzzy_best.as_ref().is_none_or(|(b, _, _)| score > *b) {
                            fuzzy_best = Some((score, entry, cand.to_string()));
                        }
                    }
                }
            }
        }
        fuzzy_best.map(|(_, entry, matched)| (entry, matched))
    }

    /// Busca reversa por título de obra conhecida (ex.: `"Disputationes Metaphysicae"` -> Suárez).
    pub fn match_by_work(&self, text: &str) -> Option<(&AuthorEntry, String)> {
        let norm_input = normalize_text(text);
        if norm_input.len() < 7 {
            return None;
        }
        // Evita falsos positivos com títulos genéricos demais.
        const GENERIC_WORKS: &[&str] = &[
            "opera",
            "opera omnia",
            "opere",
            "oeuvres",
            "obras",
            "obras completas",
            "epistulae",
            "fragmenta",
            "quodlibeta",
            "sententiae",
            "commentaria",
            "sermones",
            "ensaios",
            "estudos",
            "logik",
            "ethica",
            "metaphysica",
            "philosophie",
        ];
        if GENERIC_WORKS.contains(&norm_input.as_str()) {
            return None;
        }

        let padded_input = format!(" {norm_input} ");
        let mut best: Option<(usize, &AuthorEntry, String)> = None;

        for entry in &self.entries {
            for work in &entry.works {
                let norm_work = normalize_text(work);
                if norm_work.len() < 8 || GENERIC_WORKS.contains(&norm_work.as_str()) {
                    continue;
                }
                let exact = norm_input == norm_work;
                let work_in_input = padded_input.contains(&format!(" {norm_work} "));
                let input_in_work = norm_input.len() >= 12
                    && format!(" {norm_work} ").contains(&format!(" {norm_input} "));
                if exact || work_in_input || input_in_work {
                    let score = if exact {
                        norm_work.len() + 1000
                    } else if work_in_input {
                        norm_work.len() + 300
                    } else {
                        norm_input.len()
                    };
                    if best.as_ref().is_none_or(|(b, _, _)| score > *b) {
                        best = Some((score, entry, work.clone()));
                    }
                }
            }
        }

        best.map(|(_, entry, work)| (entry, work))
    }

    /// Expande uma consulta livre em variantes ortográficas, latinas, internacionais e termos de obra.
    pub fn expand_query(&self, raw_query: &str) -> ExpandedQuery {
        let trimmed = raw_query.trim();
        if trimmed.is_empty() {
            return ExpandedQuery {
                original: String::new(),
                canonical_author: None,
                school: None,
                suggested_folder: None,
                author_variants: Vec::new(),
                work_terms: String::new(),
                known_works: Vec::new(),
                search_queries: Vec::new(),
                international_queries: Vec::new(),
            };
        }

        if let Some((entry, matched)) = self.match_author(trimmed) {
            let work_terms = strip_matched_phrase(trimmed, &matched);
            return build_expanded(trimmed, entry, work_terms, false);
        }

        if let Some((entry, _work)) = self.match_by_work(trimmed) {
            return build_expanded(trimmed, entry, trimmed.to_string(), true);
        }

        ExpandedQuery {
            original: trimmed.to_string(),
            canonical_author: None,
            school: None,
            suggested_folder: None,
            author_variants: vec![trimmed.to_string()],
            work_terms: trimmed.to_string(),
            known_works: Vec::new(),
            search_queries: vec![trimmed.to_string()],
            international_queries: vec![trimmed.to_string()],
        }
    }
}

fn build_expanded(
    trimmed: &str,
    entry: &AuthorEntry,
    work_terms: String,
    matched_via_work: bool,
) -> ExpandedQuery {
    let mut seen = HashSet::new();
    let mut variants = Vec::new();
    for item in std::iter::once(&entry.canonical).chain(entry.variants.iter()) {
        let key = normalize_text(item);
        if !key.is_empty() && seen.insert(key) {
            variants.push(item.clone());
        }
    }

    fn sanitize_query_variant(v: &str) -> Option<String> {
        let trimmed = v.trim();
        // Descarta siglas curtas em maiúsculas (ex.: "MFS") que geram ruído extremo em acervos científicos.
        if trimmed.len() <= 4 && trimmed.chars().all(|c| c.is_ascii_uppercase()) {
            return None;
        }
        // Remove notas entre parênteses (ex.: "Averróis (Ibn Rushd)" -> "Averróis").
        let cleaned = match trimmed.split_once('(') {
            Some((head, _)) => head.trim().to_string(),
            None => trimmed.to_string(),
        };
        if cleaned.len() < 3 {
            None
        } else {
            Some(cleaned)
        }
    }

    fn push_unique(target: &mut Vec<String>, seen: &mut HashSet<String>, q: String) {
        let n = normalize_text(&q);
        if !n.is_empty() && seen.insert(n) {
            target.push(q);
        }
    }

    let mut search_queries = Vec::new();
    let mut q_seen = HashSet::new();

    push_unique(&mut search_queries, &mut q_seen, trimmed.to_string());
    // Diversifica evitando repetir formas quase idênticas (ex.: "Cajetan" e "Cajetanus" logo juntos se há outras distintas).
    let mut picked_stems: Vec<String> = Vec::new();
    for v in &variants {
        if search_queries.len() >= 6 {
            break;
        }
        let Some(clean_v) = sanitize_query_variant(v) else {
            continue;
        };
        let stem: String = normalize_latin_phonetic(&clean_v)
            .split_whitespace()
            .last()
            .unwrap_or("")
            .chars()
            .take(5)
            .collect();
        if matched_via_work && work_terms.is_empty() {
            continue;
        }
        let is_redundant = !stem.is_empty() && picked_stems.iter().any(|s| s == &stem);
        if is_redundant && variants.len() > 3 {
            continue;
        }
        if !stem.is_empty() {
            picked_stems.push(stem);
        }
        let q = if work_terms.is_empty() {
            clean_v
        } else {
            format!("{clean_v} {work_terms}")
        };
        push_unique(&mut search_queries, &mut q_seen, q);
    }
    // Completa se o filtro de diversidade deixou poucos itens.
    for v in &variants {
        if search_queries.len() >= 6 {
            break;
        }
        let Some(clean_v) = sanitize_query_variant(v) else {
            continue;
        };
        let q = if work_terms.is_empty() {
            clean_v
        } else {
            format!("{clean_v} {work_terms}")
        };
        push_unique(&mut search_queries, &mut q_seen, q);
    }

    // Consultas internacionais (priorizam formas latinas/ASCII/históricas para acervos europeus).
    let mut international_queries = Vec::new();
    let mut i_seen = HashSet::new();

    if matched_via_work {
        push_unique(&mut international_queries, &mut i_seen, trimmed.to_string());
    }
    for v in variants.iter().filter(|v| looks_international(v)).take(5) {
        let Some(clean_v) = sanitize_query_variant(v) else {
            continue;
        };
        let q = if work_terms.is_empty() {
            clean_v
        } else {
            format!("{clean_v} {work_terms}")
        };
        push_unique(&mut international_queries, &mut i_seen, q);
    }
    if international_queries.is_empty() {
        international_queries = search_queries.clone();
    } else {
        for q in &search_queries {
            if international_queries.len() >= 5 {
                break;
            }
            push_unique(&mut international_queries, &mut i_seen, q.clone());
        }
    }

    ExpandedQuery {
        original: trimmed.to_string(),
        canonical_author: Some(entry.canonical.clone()),
        school: Some(entry.school.clone()),
        suggested_folder: Some(entry.folder.clone()),
        author_variants: variants,
        work_terms,
        known_works: entry.works.clone(),
        search_queries,
        international_queries,
    }
}

/// Remove a frase do autor encontrada preservando o título/termos da obra restante.
fn strip_matched_phrase(original: &str, matched: &str) -> String {
    const HONORIFICS: &[&str] = &[
        "santo", "sao", "santa", "beato", "beata", "frei", "dom", "padre", "fr", "saint",
        "sanctus", "san", "st", "cardeal", "papa",
    ];
    let mut orig_words: Vec<&str> = original.split_whitespace().collect();
    while orig_words.len() > 1 && HONORIFICS.contains(&normalize_text(orig_words[0]).as_str()) {
        orig_words.remove(0);
    }

    let matched_tokens: Vec<String> = normalize_latin_phonetic(matched)
        .split_whitespace()
        .map(ToOwned::to_owned)
        .collect();
    if matched_tokens.is_empty() {
        return orig_words.join(" ");
    }

    let mut flat_tokens: Vec<(usize, String)> = Vec::new();
    for (idx, w) in orig_words.iter().enumerate() {
        for sub in normalize_latin_phonetic(w).split_whitespace() {
            flat_tokens.push((idx, sub.to_string()));
        }
    }

    if flat_tokens.len() >= matched_tokens.len() {
        for start in 0..=(flat_tokens.len() - matched_tokens.len()) {
            let slice = &flat_tokens[start..start + matched_tokens.len()];
            let ok = slice.iter().zip(matched_tokens.iter()).all(|((_, a), b)| {
                a == b || (a.len() >= 6 && b.len() >= 6 && levenshtein_within(a, b, 1))
            });
            if ok {
                let drop_start = slice.first().map(|(i, _)| *i).unwrap_or(0);
                let drop_end = slice.last().map(|(i, _)| *i).unwrap_or(0);
                let mut rest = Vec::new();
                for (idx, w) in orig_words.iter().enumerate() {
                    if idx < drop_start || idx > drop_end {
                        rest.push(*w);
                    }
                }
                return rest
                    .join(" ")
                    .trim_matches(|c: char| matches!(c, '-' | ',' | ':' | ';'))
                    .trim()
                    .to_string();
            }
        }
    }
    orig_words.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_embutida_tem_mais_de_500_autores_sem_duplicatas() {
        let eng = OnomasticsEngine::embedded();
        assert!(
            eng.len() >= 500,
            "esperado >= 500 autores, obtido {}",
            eng.len()
        );
        let mut seen = HashSet::new();
        let mut dupes = Vec::new();
        for e in eng.entries() {
            let key = normalize_text(&e.canonical);
            if !seen.insert(key) {
                dupes.push(e.canonical.clone());
            }
        }
        assert!(
            dupes.is_empty(),
            "autores canônicos duplicados encontrados: {dupes:?}"
        );
    }

    #[test]
    fn expande_caetano_com_variacoes_latinas() {
        let eng = OnomasticsEngine::embedded();
        let ex = eng.expand_query("Caetano De Ente");
        assert_eq!(ex.canonical_author.as_deref(), Some("Tomás de Vio Caetano"));
        assert!(ex.author_variants.iter().any(|v| v == "Cajetanus"));
        assert!(ex.author_variants.iter().any(|v| v == "Thomas de Vio"));
        assert_eq!(ex.work_terms, "De Ente");
        assert!(ex
            .search_queries
            .iter()
            .any(|q| q.contains("De Ente") && q != "Caetano De Ente"));
        assert!(!ex.international_queries.is_empty());
    }

    #[test]
    fn expande_autores_chaves_escolasticos_e_platonicos() {
        let eng = OnomasticsEngine::embedded();
        for (input, expected) in [
            ("Zumel", "Francisco Zumel"),
            ("Ficinus", "Marsilio Ficino"),
            ("Poinsot", "João de São Tomás"),
            ("Banez", "Domingo Báñez"),
            ("Suarez", "Francisco Suárez"),
            ("Duns Scotus", "João Duns Escoto"),
            ("Ockham", "Guilherme de Ockham"),
            ("Procli", "Proclo"),
            ("Clement of Alexandria", "Clemente de Alexandria"),
            ("Capreolus", "João Capreolo"),
            ("Ferrariensis", "Francisco Silvestre de Ferrara"),
            ("Lullus", "Ramon Llull"),
            ("Maimonides", "Maimônides"),
            ("Cusanus", "Nicolau de Cusa"),
            ("Schelling", "Friedrich Wilhelm Joseph Schelling"),
            ("Avicebron", "Salomão ibn Gabirol (Avicebron)"),
            ("Hasdai Crescas", "Hasdai Crescas"),
            ("Bellarmino", "Roberto Belarmino"),
            ("Eustratius", "Eustrácio de Niceia"),
            ("Lima Vaz", "Henrique Cláudio de Lima Vaz"),
            ("Eudoro de Sousa", "Eudoro de Sousa"),
        ] {
            let ex = eng.expand_query(input);
            assert_eq!(
                ex.canonical_author.as_deref(),
                Some(expected),
                "falhou para entrada '{input}'"
            );
        }
    }

    #[test]
    fn busca_reversa_por_obra_conhecida() {
        let eng = OnomasticsEngine::embedded();
        let ex1 = eng.expand_query("Disputationes Metaphysicae");
        assert_eq!(ex1.canonical_author.as_deref(), Some("Francisco Suárez"));

        let ex2 = eng.expand_query("Theologia Platonica");
        assert!(
            matches!(
                ex2.canonical_author.as_deref(),
                Some("Proclo") | Some("Marsilio Ficino")
            ),
            "obtido: {:?}",
            ex2.canonical_author
        );

        let ex2b = eng.expand_query("De Triplici Vita");
        assert_eq!(ex2b.canonical_author.as_deref(), Some("Marsilio Ficino"));

        let ex3 = eng.expand_query("De Rerum Natura");
        assert_eq!(ex3.canonical_author.as_deref(), Some("Lucrécio"));
    }

    #[test]
    fn tolerancia_erro_digitacao_e_honorificos() {
        let eng = OnomasticsEngine::embedded();
        // Erro de 1 caractere
        let ex_typo = eng.expand_query("Cajetanos");
        assert_eq!(
            ex_typo.canonical_author.as_deref(),
            Some("Tomás de Vio Caetano")
        );
        // Honorífico + ortografia latina
        let ex_hon = eng.expand_query("Santo Tomas de Aquino Summa");
        assert_eq!(ex_hon.canonical_author.as_deref(), Some("Tomás de Aquino"));
        assert_eq!(ex_hon.work_terms, "Summa");
        // Ligaduras latinas æ/œ
        assert_eq!(normalize_latin_phonetic("Ægidius"), "egidius");
        assert_eq!(normalize_latin_phonetic("Bœthius"), "betius");
        // Pontuação em `strip_matched_phrase`
        let ex_punct = eng.expand_query("Caetano, De Ente");
        assert_eq!(ex_punct.work_terms, "De Ente");
        // Não deve disparar fuzzy de 1 token em consulta multi-palavra não relacionada
        let ex_multi = eng.expand_query("Cajetanos recipes cookbook");
        assert!(ex_multi.canonical_author.is_none());
        // Genérico não deve gerar falso positivo de obra
        let ex_gen = eng.expand_query("Opera Omnia");
        assert!(ex_gen.canonical_author.is_none());
    }

    #[test]
    fn mescla_onomastica_customizada() {
        let mut eng = OnomasticsEngine::embedded();
        let before = eng.len();
        eng.merge_toml_str(
            r#"
[[authors]]
canonical = "Autor Personalizado Teste"
school = "Tomismo"
folder = "Escolástica/Tomismo/Autor Teste"
variants = ["Auctor Testis", "Testensis"]
works = ["De Probatione"]
"#,
        )
        .unwrap();
        assert_eq!(eng.len(), before + 1);
        let ex = eng.expand_query("Testensis");
        assert_eq!(
            ex.canonical_author.as_deref(),
            Some("Autor Personalizado Teste")
        );
    }
}
