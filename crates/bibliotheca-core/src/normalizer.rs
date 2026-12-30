//! Normalização determinística de nomes de arquivos PDF (`<= 180` chars, UTF-8 limpo).

use once_cell::sync::Lazy;
use regex::Regex;

use crate::volumes::VolumeDivision;

/// Limite máximo de caracteres incluindo a extensão `.pdf`.
pub const MAX_FILENAME_CHARS: usize = 180;

static MULTI_SPACE_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"\s+").unwrap());

/// Remove caracteres proibidos no Windows/POSIX preservando acentuação limpa em UTF-8.
pub fn sanitize_component(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\x00'..='\x1f' => out.push(' '),
            '\u{2013}' | '\u{2014}' => out.push('-'),
            _ => out.push(ch),
        }
    }
    MULTI_SPACE_RE
        .replace_all(&out, " ")
        .trim()
        .trim_end_matches(['.', ' '])
        .to_string()
}

/// Resume subtítulos longos seiscentistas sem cortar palavras no meio.
fn truncate_elegantly(title: &str, max_chars: usize) -> String {
    if title.chars().count() <= max_chars {
        return title.to_string();
    }
    for sep in [
        " - ",
        "; ",
        ", sive ",
        ", seu ",
        ", in quo ",
        ", ubi ",
        ", ",
    ] {
        if let Some((head, _)) = title.split_once(sep) {
            let trimmed = head.trim();
            let len = trimmed.chars().count();
            if len >= 16 && len <= max_chars {
                return trimmed.to_string();
            }
        }
    }
    let collected: String = title.chars().take(max_chars).collect();
    let trimmed = if let Some((left, _)) = collected.rsplit_once(' ') {
        left
    } else {
        collected.as_str()
    };
    trimmed
        .trim_end_matches(['.', ',', ';', ':', '-', ' '])
        .to_string()
}

/// Monta o nome normalizado de arquivo PDF:
/// - Volume único: `Autor - Título da Obra [Edição ou Local, Ano].pdf`
/// - Multivolume:  `Autor - Título da Obra - T01_V02 [Edição ou Local, Ano].pdf`
pub fn build_normalized_filename(
    author: &str,
    title: &str,
    division: Option<&VolumeDivision>,
    edition_or_place: Option<&str>,
    year: Option<u16>,
) -> String {
    let ext = ".pdf";
    let clean_author = {
        let s = sanitize_component(author);
        if s.is_empty() {
            "Autor Desconhecido".to_string()
        } else {
            s
        }
    };
    let clean_title = {
        let s = sanitize_component(title);
        if s.is_empty() {
            "Obra Sem Título".to_string()
        } else {
            s
        }
    };

    let div_suffix = division
        .filter(|d| !d.is_empty())
        .map(|d| format!(" - {}", d.format_code()))
        .unwrap_or_default();

    let mut bracket_parts = Vec::new();
    if let Some(place) = edition_or_place {
        let ep = sanitize_component(place);
        if !ep.is_empty() {
            bracket_parts.push(ep);
        }
    }
    if let Some(y) = year {
        bracket_parts.push(y.to_string());
    }
    let bracket = if bracket_parts.is_empty() {
        String::new()
    } else {
        format!(" [{}]", bracket_parts.join(", "))
    };

    let fixed_len = clean_author.chars().count()
        + " - ".len()
        + div_suffix.chars().count()
        + bracket.chars().count()
        + ext.len();

    let available_for_title = MAX_FILENAME_CHARS.saturating_sub(fixed_len).max(24);
    let final_title = truncate_elegantly(&clean_title, available_for_title);

    let mut stem = sanitize_component(&format!(
        "{clean_author} - {final_title}{div_suffix}{bracket}"
    ));
    if stem.chars().count() + ext.len() > MAX_FILENAME_CHARS {
        let hard_cap = MAX_FILENAME_CHARS - ext.len();
        stem = truncate_elegantly(&stem, hard_cap);
    }
    format!("{stem}{ext}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formata_volume_unico_e_multivolume() {
        assert_eq!(
            build_normalized_filename(
                "Marsilio Ficino",
                "De Religione Christiana",
                None,
                Some("Parisiis"),
                Some(1559)
            ),
            "Marsilio Ficino - De Religione Christiana [Parisiis, 1559].pdf"
        );
        let div = VolumeDivision {
            tomus: Some(1),
            volumen: Some(2),
            ..Default::default()
        };
        assert_eq!(
            build_normalized_filename(
                "Francisco Suárez",
                "Opera Omnia",
                Some(&div),
                Some("Vivès"),
                Some(1856)
            ),
            "Francisco Suárez - Opera Omnia - T01_V02 [Vivès, 1856].pdf"
        );
    }

    #[test]
    fn remove_caracteres_proibidos_e_respeita_limite_180() {
        let long_title = "Disputationes Metaphysicae: in quo universa doctrina aristotelica, sive de ente et essentia et proprietatibus eius, cum multis quaestionibus valde utilibus et necessariis ad intelligentiam totius philosophiae";
        let name = build_normalized_filename(
            "Autor: Teste?",
            long_title,
            None,
            Some("Lugduni / Venetiis"),
            Some(1614),
        );
        assert!(name.ends_with(".pdf"));
        assert!(
            name.chars().count() <= MAX_FILENAME_CHARS,
            "len={}",
            name.chars().count()
        );
        assert!(!name.contains(':'));
        assert!(!name.contains('?'));
        assert!(!name.contains('/'));
    }
}
