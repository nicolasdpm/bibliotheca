//! Auditoria forense e edição atômica de metadados Info/XMP em PDFs via `lopdf` + SHA-256.

use std::fs::{self, File};
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};

use lopdf::{Document, Object, StringFormat};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::{CoreError, Result};

/// Classificação forense da saúde e pesquisabilidade de um arquivo PDF.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PdfClassification {
    /// PDF íntegro com camada de texto legível e densidade normal.
    IntegroComTexto,
    /// PDF íntegro, porém composto apenas por imagens (sem OCR/texto).
    EscaneadoSemTexto,
    /// PDF suspeito: muito curto ou com baixíssima densidade de palavras (possível índice/capa/stub).
    SuspeitoStub,
    /// PDF truncado, inválido ou impossível de abrir.
    Corrompido,
}

impl PdfClassification {
    pub fn label_pt(&self) -> &'static str {
        match self {
            Self::IntegroComTexto => "Íntegro (com texto)",
            Self::EscaneadoSemTexto => "Escaneado (sem texto)",
            Self::SuspeitoStub => "Suspeito / Stub",
            Self::Corrompido => "Corrompido",
        }
    }
}

/// Metadados básicos do dicionário `Info` do PDF.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PdfMetadata {
    pub title: Option<String>,
    pub author: Option<String>,
    pub subject: Option<String>,
    pub keywords: Option<String>,
    pub creator: Option<String>,
    pub producer: Option<String>,
}

/// Patch parcial para atualização segura de metadados do PDF.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PdfMetadataPatch {
    pub title: Option<String>,
    pub author: Option<String>,
    pub subject: Option<String>,
    pub keywords: Option<String>,
    pub creator: Option<String>,
}

/// Relatório forense completo de um arquivo PDF local.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PdfAuditReport {
    pub path: PathBuf,
    pub size_bytes: u64,
    pub sha256: String,
    pub page_count: u32,
    pub words_sampled: usize,
    pub pages_sampled: usize,
    pub words_per_page: f32,
    pub classification: PdfClassification,
    pub metadata: PdfMetadata,
    pub warnings: Vec<String>,
}

/// Calcula o hash SHA-256 de um arquivo em streaming.
pub fn compute_sha256(path: &Path) -> Result<String> {
    let file = File::open(path).map_err(|source| CoreError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let mut reader = BufReader::with_capacity(1024 * 1024, file);
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = reader.read(&mut buf).map_err(|source| CoreError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

fn decode_pdf_string(obj: &Object) -> Option<String> {
    match obj {
        Object::String(bytes, _) => {
            if bytes.starts_with(&[0xFE, 0xFF]) && bytes.len() >= 2 {
                let u16s: Vec<u16> = bytes[2..]
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|c| u16::from_be_bytes([c[0], c[1]]))
                    .collect();
                Some(String::from_utf16_lossy(&u16s).trim().to_string())
            } else {
                Some(String::from_utf8_lossy(bytes).trim().to_string())
            }
        }
        _ => None,
    }
}

fn extract_metadata_from_doc(doc: &Document) -> PdfMetadata {
    let mut meta = PdfMetadata::default();
    let Ok(info_ref) = doc.trailer.get(b"Info") else {
        return meta;
    };
    let Ok(info_obj) = (match info_ref {
        Object::Reference(id) => doc.get_object(*id),
        other => Ok(other),
    }) else {
        return meta;
    };
    let Ok(dict) = info_obj.as_dict() else {
        return meta;
    };
    meta.title = dict
        .get(b"Title")
        .ok()
        .and_then(decode_pdf_string)
        .filter(|s| !s.is_empty());
    meta.author = dict
        .get(b"Author")
        .ok()
        .and_then(decode_pdf_string)
        .filter(|s| !s.is_empty());
    meta.subject = dict
        .get(b"Subject")
        .ok()
        .and_then(decode_pdf_string)
        .filter(|s| !s.is_empty());
    meta.keywords = dict
        .get(b"Keywords")
        .ok()
        .and_then(decode_pdf_string)
        .filter(|s| !s.is_empty());
    meta.creator = dict
        .get(b"Creator")
        .ok()
        .and_then(decode_pdf_string)
        .filter(|s| !s.is_empty());
    meta.producer = dict
        .get(b"Producer")
        .ok()
        .and_then(decode_pdf_string)
        .filter(|s| !s.is_empty());
    meta
}

/// Lê os metadados do dicionário Info de um PDF.
pub fn read_pdf_metadata(path: &Path) -> Result<PdfMetadata> {
    let doc = Document::load(path).map_err(|e| CoreError::PdfParse {
        path: path.to_path_buf(),
        message: e.to_string(),
    })?;
    Ok(extract_metadata_from_doc(&doc))
}

/// Executa auditoria forense completa de um PDF local.
pub fn audit_pdf(path: &Path) -> Result<PdfAuditReport> {
    let meta_fs = fs::metadata(path).map_err(|source| CoreError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let size_bytes = meta_fs.len();
    let sha256 = compute_sha256(path)?;
    let mut warnings = Vec::new();

    if size_bytes < 5 {
        return Ok(PdfAuditReport {
            path: path.to_path_buf(),
            size_bytes,
            sha256,
            page_count: 0,
            words_sampled: 0,
            pages_sampled: 0,
            words_per_page: 0.0,
            classification: PdfClassification::Corrompido,
            metadata: PdfMetadata::default(),
            warnings: vec!["Arquivo vazio ou truncado (< 5 bytes).".into()],
        });
    }

    // Verifica assinatura mágica %PDF-
    let mut magic = [0u8; 5];
    {
        let mut f = File::open(path).map_err(|source| CoreError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        f.read_exact(&mut magic).map_err(|source| CoreError::Io {
            path: path.to_path_buf(),
            source,
        })?;
    }
    if &magic != b"%PDF-" {
        return Ok(PdfAuditReport {
            path: path.to_path_buf(),
            size_bytes,
            sha256,
            page_count: 0,
            words_sampled: 0,
            pages_sampled: 0,
            words_per_page: 0.0,
            classification: PdfClassification::Corrompido,
            metadata: PdfMetadata::default(),
            warnings: vec!["Assinatura mágica '%PDF-' ausente.".into()],
        });
    }

    let doc = match Document::load(path) {
        Ok(d) => d,
        Err(e) => {
            return Ok(PdfAuditReport {
                path: path.to_path_buf(),
                size_bytes,
                sha256,
                page_count: 0,
                words_sampled: 0,
                pages_sampled: 0,
                words_per_page: 0.0,
                classification: PdfClassification::Corrompido,
                metadata: PdfMetadata::default(),
                warnings: vec![format!("Falha ao interpretar estrutura PDF: {e}")],
            });
        }
    };

    let metadata = extract_metadata_from_doc(&doc);
    let pages = doc.get_pages();
    let page_count = pages.len() as u32;
    if page_count == 0 {
        return Ok(PdfAuditReport {
            path: path.to_path_buf(),
            size_bytes,
            sha256,
            page_count: 0,
            words_sampled: 0,
            pages_sampled: 0,
            words_per_page: 0.0,
            classification: PdfClassification::Corrompido,
            metadata,
            warnings: vec!["PDF não contém páginas legíveis.".into()],
        });
    }

    // Amostra até 20 páginas distribuídas (inclui início onde costumam estar folhas de rosto)
    let page_nums: Vec<u32> = pages.keys().copied().collect();
    let sample_nums: Vec<u32> = if page_nums.len() <= 20 {
        page_nums
    } else {
        let step = (page_nums.len() as f32 / 20.0).max(1.0);
        (0..20)
            .map(|i| page_nums[((i as f32 * step) as usize).min(page_nums.len() - 1)])
            .collect()
    };

    let mut words_sampled = 0usize;
    for pnum in &sample_nums {
        if let Ok(text) = doc.extract_text(&[*pnum]) {
            words_sampled += text.split_whitespace().count();
        }
    }
    let pages_sampled = sample_nums.len();
    let words_per_page = if pages_sampled > 0 {
        words_sampled as f32 / pages_sampled as f32
    } else {
        0.0
    };

    let classification = if page_count <= 20 && words_per_page < 20.0 && size_bytes < 400_000 {
        warnings
            .push("Documento muito curto ou com pouquíssimo texto (possível stub/índice).".into());
        PdfClassification::SuspeitoStub
    } else if words_per_page < 15.0 {
        warnings
            .push("Baixíssima camada de texto detectada (provável PDF escaneado sem OCR).".into());
        PdfClassification::EscaneadoSemTexto
    } else if page_count < 16 && words_per_page < 80.0 {
        warnings.push("Extensão reduzida; verifique se não é apenas prefácio/índice.".into());
        PdfClassification::SuspeitoStub
    } else {
        PdfClassification::IntegroComTexto
    };

    Ok(PdfAuditReport {
        path: path.to_path_buf(),
        size_bytes,
        sha256,
        page_count,
        words_sampled,
        pages_sampled,
        words_per_page,
        classification,
        metadata,
        warnings,
    })
}

fn encode_pdf_string(value: &str) -> Object {
    if value.is_ascii() {
        Object::String(value.as_bytes().to_vec(), StringFormat::Literal)
    } else {
        let mut bytes = vec![0xFE, 0xFF];
        for unit in value.encode_utf16() {
            bytes.extend_from_slice(&unit.to_be_bytes());
        }
        Object::String(bytes, StringFormat::Hexadecimal)
    }
}

/// Atualiza metadados `Info` do PDF de maneira atômica (grava em arquivo temporário e substitui).
pub fn write_pdf_metadata(path: &Path, patch: &PdfMetadataPatch) -> Result<PdfMetadata> {
    let mut doc = Document::load(path).map_err(|e| CoreError::PdfParse {
        path: path.to_path_buf(),
        message: e.to_string(),
    })?;

    let info_id = match doc.trailer.get(b"Info") {
        Ok(Object::Reference(id)) => *id,
        _ => {
            let new_id = doc.add_object(Object::Dictionary(lopdf::Dictionary::new()));
            doc.trailer.set("Info", Object::Reference(new_id));
            new_id
        }
    };

    let dict = doc
        .get_object_mut(info_id)
        .and_then(Object::as_dict_mut)
        .map_err(|e| CoreError::PdfParse {
            path: path.to_path_buf(),
            message: format!("Dicionário Info inválido: {e}"),
        })?;

    if let Some(ref v) = patch.title {
        dict.set("Title", encode_pdf_string(v));
    }
    if let Some(ref v) = patch.author {
        dict.set("Author", encode_pdf_string(v));
    }
    if let Some(ref v) = patch.subject {
        dict.set("Subject", encode_pdf_string(v));
    }
    if let Some(ref v) = patch.keywords {
        dict.set("Keywords", encode_pdf_string(v));
    }
    if let Some(ref v) = patch.creator {
        dict.set("Creator", encode_pdf_string(v));
    }

    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let tmp_path = parent.join(format!(
        ".{}.{}.tmp",
        path.file_name().and_then(|s| s.to_str()).unwrap_or("pdf"),
        uuid::Uuid::new_v4()
    ));

    doc.save(&tmp_path).map_err(|e| CoreError::PdfParse {
        path: path.to_path_buf(),
        message: format!("Falha ao gravar PDF temporário: {e}"),
    })?;

    // Substituição atômica com fallback para Windows (onde rename não sobrescreve destino existente).
    #[cfg(windows)]
    {
        if path.exists() {
            let backup = parent.join(format!(".{}.bak", uuid::Uuid::new_v4()));
            fs::rename(path, &backup).map_err(|source| CoreError::Io {
                path: path.to_path_buf(),
                source,
            })?;
            if let Err(err) = fs::rename(&tmp_path, path) {
                let _ = fs::rename(&backup, path);
                let _ = fs::remove_file(&tmp_path);
                return Err(CoreError::Io {
                    path: path.to_path_buf(),
                    source: err,
                });
            }
            let _ = fs::remove_file(&backup);
        } else {
            fs::rename(&tmp_path, path).map_err(|source| CoreError::Io {
                path: path.to_path_buf(),
                source,
            })?;
        }
    }
    #[cfg(not(windows))]
    {
        fs::rename(&tmp_path, path).map_err(|source| CoreError::Io {
            path: path.to_path_buf(),
            source,
        })?;
    }

    read_pdf_metadata(path)
}

/// Utilitário para gerar um PDF mínimo válido (usado em testes e diagnósticos).
#[cfg(test)]
pub fn create_synthetic_pdf(path: &Path, text: Option<&str>) -> Result<()> {
    use lopdf::{content::Content, content::Operation, dictionary};
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let font_id = doc.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "Type1",
        "BaseFont" => "Helvetica",
    });
    let resources_id = doc.add_object(dictionary! {
        "Font" => dictionary! { "F1" => font_id },
    });

    let ops = if let Some(body) = text {
        let mut o = vec![
            Operation::new("BT", vec![]),
            Operation::new("Tf", vec!["F1".into(), 12.into()]),
            Operation::new("Td", vec![48.into(), 740.into()]),
        ];
        for (i, line) in body.lines().enumerate() {
            if i > 0 {
                o.push(Operation::new("Td", vec![0.into(), (-16).into()]));
            }
            o.push(Operation::new("Tj", vec![Object::string_literal(line)]));
        }
        o.push(Operation::new("ET", vec![]));
        o
    } else {
        vec![]
    };
    let content = Content { operations: ops };
    let content_id = doc.add_object(lopdf::Stream::new(
        dictionary! {},
        content.encode().unwrap(),
    ));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
        "Contents" => content_id,
        "Resources" => resources_id,
    });
    let pages = dictionary! {
        "Type" => "Pages",
        "Kids" => vec![page_id.into()],
        "Count" => 1,
    };
    doc.objects.insert(pages_id, Object::Dictionary(pages));
    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog_id);
    doc.compress();
    doc.save(path).map_err(|e| CoreError::PdfParse {
        path: path.to_path_buf(),
        message: e.to_string(),
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn audita_pdf_com_texto_escaneado_e_corrompido() {
        let dir = tempdir().unwrap();

        let rich = dir.path().join("rich.pdf");
        let text = "Marsilio Ficino Theologia Platonica de Immortalitate Animorum\n".repeat(12);
        create_synthetic_pdf(&rich, Some(&text)).unwrap();
        let rep_rich = audit_pdf(&rich).unwrap();
        assert_eq!(rep_rich.page_count, 1);
        assert!(rep_rich.words_per_page > 20.0);
        assert_eq!(rep_rich.sha256.len(), 64);

        let empty = dir.path().join("empty.pdf");
        create_synthetic_pdf(&empty, None).unwrap();
        let rep_empty = audit_pdf(&empty).unwrap();
        assert_eq!(rep_empty.classification, PdfClassification::SuspeitoStub);

        let broken = dir.path().join("broken.pdf");
        fs::write(&broken, b"nao sou um pdf valido").unwrap();
        let rep_broken = audit_pdf(&broken).unwrap();
        assert_eq!(rep_broken.classification, PdfClassification::Corrompido);
    }

    #[test]
    fn edita_e_rele_metadados_utf8_atomicamente() {
        let dir = tempdir().unwrap();
        let pdf = dir.path().join("meta.pdf");
        create_synthetic_pdf(&pdf, Some("Thomas de Vio Cajetanus Opera Omnia")).unwrap();

        let updated = write_pdf_metadata(
            &pdf,
            &PdfMetadataPatch {
                title: Some("In Summam Theologiae - T01".into()),
                author: Some("Tomás de Vio Caetano".into()),
                subject: Some("Tomismo".into()),
                keywords: Some("Lugduni, 1540, Cajetanus".into()),
                creator: Some("Bibliotheca".into()),
            },
        )
        .unwrap();

        assert_eq!(updated.title.as_deref(), Some("In Summam Theologiae - T01"));
        assert_eq!(updated.author.as_deref(), Some("Tomás de Vio Caetano"));
        assert_eq!(updated.subject.as_deref(), Some("Tomismo"));
        assert_eq!(updated.creator.as_deref(), Some("Bibliotheca"));
    }
}
