//! Exportação acadêmica de metadados bibliográficos: BibTeX, RIS, CSV e Markdown.

use serde::{Deserialize, Serialize};

/// Item bibliográfico genérico para exportação (tanto de buscas quanto do catálogo local).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExportRecord {
    pub id: String,
    pub author: String,
    pub title: String,
    pub year: Option<u16>,
    pub publisher_or_place: String,
    pub source: String,
    pub url_or_path: String,
    pub language: String,
    pub volume: String,
    pub pages: Option<u32>,
}

fn bibtex_key(rec: &ExportRecord, idx: usize) -> String {
    let surname: String = rec
        .author
        .split_whitespace()
        .last()
        .unwrap_or("obra")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_lowercase();
    let yr = rec
        .year
        .map(|y| y.to_string())
        .unwrap_or_else(|| "sd".into());
    if surname.is_empty() {
        format!("ref{idx}_{yr}")
    } else {
        format!("{surname}{yr}_{idx}")
    }
}

/// Exporta registros em formato BibTeX (`.bib`).
pub fn export_bibtex(records: &[ExportRecord]) -> String {
    let mut out = String::new();
    for (idx, r) in records.iter().enumerate() {
        let key = bibtex_key(r, idx + 1);
        out.push_str(&format!("@book{{{key},\n"));
        out.push_str(&format!("  author    = {{{}}},\n", r.author));
        out.push_str(&format!("  title     = {{{}}},\n", r.title));
        if let Some(y) = r.year {
            out.push_str(&format!("  year      = {{{y}}},\n"));
        }
        if !r.publisher_or_place.is_empty() {
            out.push_str(&format!("  publisher = {{{}}},\n", r.publisher_or_place));
        }
        if !r.volume.is_empty() {
            out.push_str(&format!("  volume    = {{{}}},\n", r.volume));
        }
        if !r.language.is_empty() {
            out.push_str(&format!("  language  = {{{}}},\n", r.language));
        }
        if !r.url_or_path.is_empty() {
            out.push_str(&format!("  url       = {{{}}},\n", r.url_or_path));
        }
        out.push_str(&format!("  note      = {{Fonte: {}}}\n", r.source));
        out.push_str("}\n\n");
    }
    out
}

/// Exporta registros em formato RIS (compatível com Zotero/Mendeley/EndNote).
pub fn export_ris(records: &[ExportRecord]) -> String {
    let mut out = String::new();
    for r in records {
        out.push_str("TY  - BOOK\n");
        out.push_str(&format!("AU  - {}\n", r.author));
        out.push_str(&format!("TI  - {}\n", r.title));
        if let Some(y) = r.year {
            out.push_str(&format!("PY  - {y}\n"));
        }
        if !r.publisher_or_place.is_empty() {
            out.push_str(&format!("PB  - {}\n", r.publisher_or_place));
        }
        if !r.volume.is_empty() {
            out.push_str(&format!("VL  - {}\n", r.volume));
        }
        if !r.language.is_empty() {
            out.push_str(&format!("LA  - {}\n", r.language));
        }
        if !r.url_or_path.is_empty() {
            out.push_str(&format!("UR  - {}\n", r.url_or_path));
        }
        out.push_str(&format!("DB  - {}\n", r.source));
        out.push_str("ER  - \n\n");
    }
    out
}

fn csv_escape(s: &str) -> String {
    if s.contains(',') || s.contains('"') || s.contains('\n') || s.contains('\r') {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

/// Exporta registros em formato CSV UTF-8.
pub fn export_csv(records: &[ExportRecord]) -> String {
    let mut out =
        String::from("autor,titulo,ano,volume,editora_local,idioma,paginas,fonte,url_ou_caminho\n");
    for r in records {
        let fields = [
            csv_escape(&r.author),
            csv_escape(&r.title),
            r.year.map(|y| y.to_string()).unwrap_or_default(),
            csv_escape(&r.volume),
            csv_escape(&r.publisher_or_place),
            csv_escape(&r.language),
            r.pages.map(|p| p.to_string()).unwrap_or_default(),
            csv_escape(&r.source),
            csv_escape(&r.url_or_path),
        ];
        out.push_str(&fields.join(","));
        out.push('\n');
    }
    out
}

/// Exporta registros em tabela Markdown limpa.
pub fn export_markdown(records: &[ExportRecord]) -> String {
    let mut out =
        String::from("| Autor | Título | Ano | Volume | Idioma | Fonte | Link/Caminho |\n");
    out.push_str("| --- | --- | :---: | :---: | :---: | --- | --- |\n");
    for r in records {
        let yr = r.year.map(|y| y.to_string()).unwrap_or_else(|| "—".into());
        let vol = if r.volume.is_empty() {
            "—"
        } else {
            &r.volume
        };
        let lang = if r.language.is_empty() {
            "—"
        } else {
            &r.language
        };
        out.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} | {} |\n",
            r.author.replace('|', "\\|"),
            r.title.replace('|', "\\|"),
            yr,
            vol,
            lang,
            r.source,
            r.url_or_path
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<ExportRecord> {
        vec![ExportRecord {
            id: "1".into(),
            author: "Marsilio Ficino".into(),
            title: "Theologia Platonica".into(),
            year: Some(1482),
            publisher_or_place: "Florentiae".into(),
            source: "Internet Archive".into(),
            url_or_path: "https://archive.org/details/example".into(),
            language: "la".into(),
            volume: "T01".into(),
            pages: Some(320),
        }]
    }

    #[test]
    fn exporta_todos_os_formatos_academicos() {
        let recs = sample();
        assert!(export_bibtex(&recs).contains("@book{ficino1482_1,"));
        assert!(export_ris(&recs).contains("TY  - BOOK"));
        assert!(export_ris(&recs).contains("ER  - "));
        assert!(export_csv(&recs).contains("Marsilio Ficino,Theologia Platonica,1482,T01"));
        assert!(export_markdown(&recs)
            .contains("| Marsilio Ficino | Theologia Platonica | 1482 | T01 |"));
    }

    #[test]
    fn escapa_virgulas_aspas_e_pipes() {
        let recs = vec![ExportRecord {
            id: "2".into(),
            author: "Autor, \"Teste\"".into(),
            title: "Livro | Parte 1".into(),
            year: None,
            publisher_or_place: "Paris, Lyon".into(),
            source: "MDZ".into(),
            url_or_path: "https://example.org".into(),
            language: "la".into(),
            volume: "".into(),
            pages: None,
        }];
        let csv = export_csv(&recs);
        assert!(csv.contains("\"Autor, \"\"Teste\"\"\""));
        assert!(csv.contains("\"Paris, Lyon\""));
        let md = export_markdown(&recs);
        assert!(md.contains("Livro \\| Parte 1"));
    }
}
