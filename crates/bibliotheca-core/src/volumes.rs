//! Parser de algarismos romanos, divisões estruturais (Tomo/Volume/Parte/Livro) e Gap Report.

use std::collections::{BTreeMap, BTreeSet};

use once_cell::sync::Lazy;
use regex::Regex;
use serde::{Deserialize, Serialize};

/// Estrutura de divisão de obra multivolume ou escolástica.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct VolumeDivision {
    pub tomus: Option<u32>,
    pub volumen: Option<u32>,
    pub pars: Option<u32>,
    pub liber: Option<u32>,
}

impl VolumeDivision {
    pub fn is_empty(&self) -> bool {
        self.tomus.is_none()
            && self.volumen.is_none()
            && self.pars.is_none()
            && self.liber.is_none()
    }

    /// Formata código zero-padded com 2 dígitos (ex.: `T01_V02`, `T04_P01`).
    pub fn format_code(&self) -> String {
        let mut parts = Vec::new();
        if let Some(t) = self.tomus {
            parts.push(format!("T{t:02}"));
        }
        if let Some(v) = self.volumen {
            parts.push(format!("V{v:02}"));
        }
        if let Some(p) = self.pars {
            parts.push(format!("P{p:02}"));
        }
        if let Some(l) = self.liber {
            parts.push(format!("L{l:02}"));
        }
        parts.join("_")
    }

    /// Número principal para ordenação/detecção de lacunas.
    pub fn primary_number(&self) -> Option<u32> {
        self.tomus.or(self.volumen).or(self.pars).or(self.liber)
    }
}

/// Converte algarismo romano válido (1..=3999) em inteiro.
/// Aceita maiúsculas/minúsculas e formas seiscentistas como `MDCCCLXXXVIII` (1888).
pub fn parse_roman(raw: &str) -> Option<u32> {
    let s = raw.trim().to_ascii_uppercase();
    if s.is_empty() {
        return None;
    }
    let val = |c: char| -> Option<u32> {
        match c {
            'I' => Some(1),
            'V' => Some(5),
            'X' => Some(10),
            'L' => Some(50),
            'C' => Some(100),
            'D' => Some(500),
            'M' => Some(1000),
            _ => None,
        }
    };

    let chars: Vec<char> = s.chars().collect();
    let mut total: u32 = 0;
    let mut i = 0;
    while i < chars.len() {
        let v1 = val(chars[i])?;
        if i + 1 < chars.len() {
            let v2 = val(chars[i + 1])?;
            if v1 < v2 {
                // Valida subtrações canônicas
                let ok = matches!(
                    (v1, v2),
                    (1, 5) | (1, 10) | (10, 50) | (10, 100) | (100, 500) | (100, 1000)
                );
                if !ok {
                    return None;
                }
                total = total.checked_add(v2 - v1)?;
                i += 2;
                continue;
            }
        }
        total = total.checked_add(v1)?;
        i += 1;
    }
    if (1..=3999).contains(&total) {
        Some(total)
    } else {
        None
    }
}

/// Converte número arábico ou algarismo romano em inteiro positivo.
pub fn parse_number_or_roman(token: &str) -> Option<u32> {
    let cleaned = token
        .trim()
        .trim_matches(|c: char| matches!(c, '.' | ',' | ':' | ';'));
    if cleaned.is_empty() {
        return None;
    }
    if cleaned.chars().all(|c| c.is_ascii_digit()) {
        let n = cleaned.parse::<u32>().ok()?;
        if n > 0 && n <= 3999 {
            return Some(n);
        }
        return None;
    }
    parse_roman(cleaned)
}

static TOMUS_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)\b(?:tomus|tomo|tome|tom\.?|t\.?)\s*([ivxlcdm]+|\d+)\b").unwrap()
});
static VOL_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)\b(?:volumen|volume|vol\.?|band|bd\.?|v\.?)\s*([ivxlcdm]+|\d+)\b").unwrap()
});
static PARS_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)\b(?:pars|parte|part|abtheilung|abth\.?|abt\.?|p\.?)\s*([ivxlcdm]+|\d+)\b")
        .unwrap()
});
static LIBER_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)\b(?:liber|livro|livre|book|lib\.?|l\.?)\s*([ivxlcdm]+|\d+)\b").unwrap()
});
static YEAR_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"\b(1[4-9]\d{2}|20[0-2]\d)\b").unwrap());
static ROMAN_YEAR_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"\b(M[CDXLIVM]{3,14})\b").unwrap());
static CODE_TAG_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)\bT(\d{2})(?:_V(\d{2}))?(?:_P(\d{2}))?(?:_L(\d{2}))?\b").unwrap()
});

/// Extrai estrutura de Tomo/Volume/Parte/Livro e ano (arábico ou romano) de um título ou nome de arquivo.
pub fn extract_division_and_year(text: &str) -> (VolumeDivision, Option<u16>) {
    let mut div = VolumeDivision::default();

    // Se já houver tag normalizada T01_V02_P01, respeita diretamente.
    if let Some(cap) = CODE_TAG_RE.captures(text) {
        div.tomus = cap.get(1).and_then(|m| m.as_str().parse().ok());
        div.volumen = cap.get(2).and_then(|m| m.as_str().parse().ok());
        div.pars = cap.get(3).and_then(|m| m.as_str().parse().ok());
        div.liber = cap.get(4).and_then(|m| m.as_str().parse().ok());
    } else {
        if let Some(cap) = TOMUS_RE.captures(text) {
            div.tomus = parse_number_or_roman(&cap[1]);
        }
        if let Some(cap) = VOL_RE.captures(text) {
            let n = parse_number_or_roman(&cap[1]);
            // Evita capturar "v. 15" como volume quando for apenas abreviação ambígua de página
            if n.is_some_and(|x| x <= 200) {
                div.volumen = n;
            }
        }
        if let Some(cap) = PARS_RE.captures(text) {
            let n = parse_number_or_roman(&cap[1]);
            if n.is_some_and(|x| x <= 50) {
                div.pars = n;
            }
        }
        if let Some(cap) = LIBER_RE.captures(text) {
            let n = parse_number_or_roman(&cap[1]);
            if n.is_some_and(|x| x <= 100) {
                div.liber = n;
            }
        }
    }

    let mut year: Option<u16> = YEAR_RE
        .captures_iter(text)
        .filter_map(|c| c[1].parse::<u16>().ok())
        .find(|&y| (1450..=2029).contains(&y));

    if year.is_none() {
        for cap in ROMAN_YEAR_RE.captures_iter(text) {
            if let Some(n) = parse_roman(&cap[1]) {
                if (1450..=2029).contains(&n) {
                    year = Some(n as u16);
                    break;
                }
            }
        }
    }

    (div, year)
}

/// Entrada resumida para análise de lacunas em séries multivolume.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SeriesEntry {
    pub series_key: String,
    pub author: String,
    pub work_title: String,
    pub division: VolumeDivision,
    pub label: String,
}

/// Relatório de completude e lacunas de uma série multivolume.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SeriesGapReport {
    pub series_key: String,
    pub author: String,
    pub work_title: String,
    pub present_numbers: Vec<u32>,
    pub missing_numbers: Vec<u32>,
    pub duplicate_numbers: Vec<u32>,
    pub total_entries: usize,
    pub is_complete: bool,
}

/// Analisa coleções multivolume e devolve um Gap Report estruturado por série.
pub fn analyze_series_gaps(entries: &[SeriesEntry]) -> Vec<SeriesGapReport> {
    let mut groups: BTreeMap<String, Vec<&SeriesEntry>> = BTreeMap::new();
    for entry in entries {
        if entry.division.primary_number().is_some() {
            groups
                .entry(entry.series_key.clone())
                .or_default()
                .push(entry);
        }
    }

    let mut reports = Vec::new();
    for (series_key, items) in groups {
        let mut counts: BTreeMap<u32, usize> = BTreeMap::new();
        for item in &items {
            if let Some(n) = item.division.primary_number() {
                *counts.entry(n).or_insert(0) += 1;
            }
        }
        if counts.len() < 2 && items.len() < 2 {
            continue;
        }
        let present_set: BTreeSet<u32> = counts.keys().copied().collect();
        let min_n = 1u32;
        let max_n = *present_set.iter().max().unwrap_or(&0);
        let missing_numbers: Vec<u32> = (min_n..=max_n)
            .filter(|n| !present_set.contains(n))
            .collect();
        let duplicate_numbers: Vec<u32> = counts
            .iter()
            .filter_map(|(&n, &cnt)| if cnt > 1 { Some(n) } else { None })
            .collect();
        let is_complete = missing_numbers.is_empty();
        let first = items[0];

        reports.push(SeriesGapReport {
            series_key,
            author: first.author.clone(),
            work_title: first.work_title.clone(),
            present_numbers: present_set.into_iter().collect(),
            missing_numbers,
            duplicate_numbers,
            total_entries: items.len(),
            is_complete,
        });
    }
    reports
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converte_romanos_classicos_e_seiscentistas() {
        assert_eq!(parse_roman("I"), Some(1));
        assert_eq!(parse_roman("IV"), Some(4));
        assert_eq!(parse_roman("IX"), Some(9));
        assert_eq!(parse_roman("XLII"), Some(42));
        assert_eq!(parse_roman("MDCXXXIV"), Some(1634));
        assert_eq!(parse_roman("MDCCCLXXXVIII"), Some(1888));
        assert_eq!(parse_roman("MMXXVI"), Some(2026));
        assert_eq!(parse_roman("IC"), None);
        assert_eq!(parse_roman(""), None);
    }

    #[test]
    fn extrai_tomo_parte_e_ano_romano() {
        let (div, year) = extract_division_and_year("Opera Omnia Tom. IV, Pars II MDCCCLXXXVIII");
        assert_eq!(div.tomus, Some(4));
        assert_eq!(div.pars, Some(2));
        assert_eq!(div.format_code(), "T04_P02");
        assert_eq!(year, Some(1888));
    }

    #[test]
    fn gera_gap_report_com_faltantes_e_duplicados() {
        let entries = vec![
            SeriesEntry {
                series_key: "suarez_opera".into(),
                author: "Francisco Suárez".into(),
                work_title: "Opera Omnia".into(),
                division: VolumeDivision {
                    tomus: Some(1),
                    ..Default::default()
                },
                label: "T01".into(),
            },
            SeriesEntry {
                series_key: "suarez_opera".into(),
                author: "Francisco Suárez".into(),
                work_title: "Opera Omnia".into(),
                division: VolumeDivision {
                    tomus: Some(2),
                    ..Default::default()
                },
                label: "T02".into(),
            },
            SeriesEntry {
                series_key: "suarez_opera".into(),
                author: "Francisco Suárez".into(),
                work_title: "Opera Omnia".into(),
                division: VolumeDivision {
                    tomus: Some(2),
                    ..Default::default()
                },
                label: "T02 dup".into(),
            },
            SeriesEntry {
                series_key: "suarez_opera".into(),
                author: "Francisco Suárez".into(),
                work_title: "Opera Omnia".into(),
                division: VolumeDivision {
                    tomus: Some(5),
                    ..Default::default()
                },
                label: "T05".into(),
            },
        ];
        let rep = analyze_series_gaps(&entries);
        assert_eq!(rep.len(), 1);
        assert_eq!(rep[0].present_numbers, vec![1, 2, 5]);
        assert_eq!(rep[0].missing_numbers, vec![3, 4]);
        assert_eq!(rep[0].duplicate_numbers, vec![2]);
        assert!(!rep[0].is_complete);
    }

    #[test]
    fn extrai_tag_completa_e_rejeita_romanos_invalidos() {
        let (div, year) = extract_division_and_year("Obra T02_V03_P01_L04 [Parisiis, 1650]");
        assert_eq!(div.tomus, Some(2));
        assert_eq!(div.volumen, Some(3));
        assert_eq!(div.pars, Some(1));
        assert_eq!(div.liber, Some(4));
        assert_eq!(year, Some(1650));
        assert_eq!(parse_roman("MMMM"), None);
        assert_eq!(parse_roman("VX"), None);
    }
}
