//! Dicionário onomástico e expansor ortográfico filosófico multilíngue.

use std::collections::HashSet;
use std::path::Path;

use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;

use crate::error::Result;

/// Base embutida de mais de 160 autores filosóficos.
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
    /// Consultas prontas para envio paralelo aos repositórios.
    pub search_queries: Vec<String>,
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
            || matches!(ch, '-' | '_' | ',' | '.' | ';' | ':' | '(' | ')'))
            && !last_space
        {
            out.push(' ');
            last_space = true;
        }
    }
    out.trim().to_string()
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
        let padded_input = format!(" {norm_input} ");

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
                if exact || bounded_hit {
                    let score = if exact {
                        norm_cand.len() + 1000
                    } else {
                        norm_cand.len()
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

        best.map(|(_, entry, matched)| (entry, matched))
    }

    /// Expande uma consulta livre em variantes ortográficas, latinas e termos de obra.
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
            };
        }

        if let Some((entry, matched)) = self.match_author(trimmed) {
            let work_terms = strip_matched_phrase(trimmed, &matched);
            let mut seen = HashSet::new();
            let mut variants = Vec::new();
            for item in std::iter::once(&entry.canonical).chain(entry.variants.iter()) {
                let key = normalize_text(item);
                if !key.is_empty() && seen.insert(key) {
                    variants.push(item.clone());
                }
            }

            let mut search_queries = Vec::new();
            let mut q_seen = HashSet::new();

            // Prioriza o termo original e até 5 variantes mais distintas/relevantes.
            let mut push_query = |q: String| {
                let n = normalize_text(&q);
                if !n.is_empty() && q_seen.insert(n) {
                    search_queries.push(q);
                }
            };

            push_query(trimmed.to_string());
            for v in variants.iter().take(6) {
                if work_terms.is_empty() {
                    push_query(v.clone());
                } else {
                    push_query(format!("{v} {work_terms}"));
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
            }
        } else {
            ExpandedQuery {
                original: trimmed.to_string(),
                canonical_author: None,
                school: None,
                suggested_folder: None,
                author_variants: vec![trimmed.to_string()],
                work_terms: trimmed.to_string(),
                known_works: Vec::new(),
                search_queries: vec![trimmed.to_string()],
            }
        }
    }
}

/// Remove a frase do autor encontrada preservando o título/termos da obra restante.
fn strip_matched_phrase(original: &str, matched: &str) -> String {
    let norm_tokens: Vec<String> = normalize_text(matched)
        .split_whitespace()
        .map(ToOwned::to_owned)
        .collect();
    if norm_tokens.is_empty() {
        return String::new();
    }
    let orig_words: Vec<&str> = original.split_whitespace().collect();
    let orig_norm: Vec<String> = orig_words.iter().map(|w| normalize_text(w)).collect();

    if orig_norm.len() >= norm_tokens.len() {
        for start in 0..=(orig_norm.len() - norm_tokens.len()) {
            if orig_norm[start..start + norm_tokens.len()] == norm_tokens[..] {
                let mut rest = Vec::with_capacity(orig_words.len() - norm_tokens.len());
                rest.extend_from_slice(&orig_words[..start]);
                rest.extend_from_slice(&orig_words[start + norm_tokens.len()..]);
                return rest
                    .join(" ")
                    .trim_matches(|c: char| matches!(c, '-' | ',' | ':' | ';'))
                    .trim()
                    .to_string();
            }
        }
    }
    original.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_embutida_tem_mais_de_150_autores() {
        let eng = OnomasticsEngine::embedded();
        assert!(
            eng.len() >= 150,
            "esperado >= 150 autores, obtido {}",
            eng.len()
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
            .any(|q| q.contains("Cajetanus") && q.contains("De Ente")));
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
