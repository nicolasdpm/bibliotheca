//! Organizador taxonômico local com Dry-Run obrigatório, detecção de conflitos e Undo reversível.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::catalog::CatalogDb;
use crate::error::{CoreError, Result};
use crate::normalizer::build_normalized_filename;
use crate::onomastics::{normalize_text, OnomasticsEngine};
use crate::pdf_forensics::read_pdf_metadata;
use crate::volumes::extract_division_and_year;

const EMBEDDED_TAXONOMY_TOML: &str = include_str!("../data/taxonomy_rules.toml");

#[derive(Debug, Clone, Deserialize)]
struct TaxonomyDefaults {
    fallback_folder: String,
}

#[derive(Debug, Clone, Deserialize)]
struct TaxonomyRule {
    school: String,
    folder: String,
    #[serde(default)]
    keywords: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct TaxonomyFile {
    defaults: TaxonomyDefaults,
    #[serde(default)]
    rules: Vec<TaxonomyRule>,
}

/// Motor de regras taxonômicas extensível pelo usuário.
#[derive(Debug, Clone)]
pub struct TaxonomyRules {
    fallback_folder: String,
    rules: Vec<TaxonomyRule>,
}

impl TaxonomyRules {
    pub fn embedded() -> Self {
        let parsed: TaxonomyFile = toml::from_str(EMBEDDED_TAXONOMY_TOML)
            .expect("taxonomy_rules.toml embutido deve ser válido");
        Self {
            fallback_folder: parsed.defaults.fallback_folder,
            rules: parsed.rules,
        }
    }

    pub fn load_with_custom(custom_path: Option<&Path>) -> Result<Self> {
        let mut base = Self::embedded();
        if let Some(path) = custom_path {
            if path.exists() {
                let raw = fs::read_to_string(path).map_err(|source| CoreError::Io {
                    path: path.to_path_buf(),
                    source,
                })?;
                let parsed: TaxonomyFile = toml::from_str(&raw)?;
                base.fallback_folder = parsed.defaults.fallback_folder;
                base.rules.splice(0..0, parsed.rules);
            }
        }
        Ok(base)
    }

    /// Resolve a subpasta mais adequada dado autor, título e escola detectada.
    pub fn resolve_folder(&self, school: Option<&str>, combined_text: &str) -> (String, String) {
        if let Some(s) = school {
            let norm_s = normalize_text(s);
            if let Some(r) = self
                .rules
                .iter()
                .find(|r| normalize_text(&r.school) == norm_s)
            {
                return (
                    r.folder.clone(),
                    format!("Escola identificada: {}", r.school),
                );
            }
        }
        let norm_txt = normalize_text(combined_text);
        for rule in &self.rules {
            if rule.keywords.iter().any(|k| {
                let nk = normalize_text(k);
                !nk.is_empty() && norm_txt.contains(&nk)
            }) {
                return (
                    rule.folder.clone(),
                    format!("Palavra-chave correspondente à escola {}", rule.school),
                );
            }
        }
        (
            self.fallback_folder.clone(),
            "Nenhuma regra correspondente — enviado para triagem.".into(),
        )
    }
}

/// Uma operação planejada de movimentação/renomeação.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlannedFileOp {
    pub src_path: PathBuf,
    pub dst_path: PathBuf,
    pub normalized_name: String,
    pub author: String,
    pub school: String,
    pub rationale: String,
    pub creates_dir: bool,
    pub conflict: bool,
    pub already_organized: bool,
}

/// Plano completo de organização gerado em modo Dry-Run (sem tocar no disco).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrganizationPlan {
    pub root_dir: PathBuf,
    pub operations: Vec<PlannedFileOp>,
    pub conflicts_count: usize,
    pub actionable_count: usize,
}

/// Resultado da execução real de um plano de organização.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApplyPlanReport {
    pub batch_id: Option<i64>,
    pub moved_count: usize,
    pub skipped_conflicts: usize,
    pub skipped_already_ok: usize,
}

/// Gera o plano Dry-Run para todos os arquivos PDF informados dentro de `root_dir`.
pub fn plan_organization(
    root_dir: &Path,
    pdf_files: &[PathBuf],
    onomastics: &OnomasticsEngine,
    rules: &TaxonomyRules,
) -> OrganizationPlan {
    let mut operations = Vec::new();
    let mut conflicts_count = 0usize;
    let mut actionable_count = 0usize;

    for src in pdf_files {
        let meta = read_pdf_metadata(src).unwrap_or_default();
        let file_stem = src
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Obra Sem Título");

        let probe_text = format!(
            "{} {} {}",
            meta.author.as_deref().unwrap_or(""),
            meta.title.as_deref().unwrap_or(""),
            file_stem
        );

        let (div, year) = extract_division_and_year(&probe_text);
        let matched = onomastics.match_author(&probe_text);

        let (author_label, school_opt, folder_rel, rationale) = if let Some((entry, _)) = matched {
            let folder = entry.folder.clone();
            (
                entry.canonical.clone(),
                Some(entry.school.clone()),
                folder,
                format!(
                    "Autor canônico detectado: {} ({})",
                    entry.canonical, entry.school
                ),
            )
        } else {
            let (folder, reason) = rules.resolve_folder(None, &probe_text);
            let fallback_author = meta
                .author
                .clone()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "Autor Desconhecido".into());
            (fallback_author, None, folder, reason)
        };

        let title_raw = meta
            .title
            .clone()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| file_stem.to_string());

        let normalized_name = build_normalized_filename(
            &author_label,
            &title_raw,
            if div.is_empty() { None } else { Some(&div) },
            None,
            year,
        );

        let dst_dir = folder_rel
            .split('/')
            .fold(root_dir.to_path_buf(), |acc, seg| acc.join(seg));
        let dst_path = dst_dir.join(&normalized_name);

        let already_organized = src == &dst_path;
        let creates_dir = !dst_dir.exists();
        let conflict = !already_organized && dst_path.exists();

        if conflict {
            conflicts_count += 1;
        } else if !already_organized {
            actionable_count += 1;
        }

        operations.push(PlannedFileOp {
            src_path: src.clone(),
            dst_path,
            normalized_name,
            author: author_label,
            school: school_opt.unwrap_or_else(|| "Geral".into()),
            rationale,
            creates_dir,
            conflict,
            already_organized,
        });
    }

    OrganizationPlan {
        root_dir: root_dir.to_path_buf(),
        operations,
        conflicts_count,
        actionable_count,
    }
}

/// Aplica um plano de organização (jamais sobrescreve arquivos existentes) e grava lote de Undo.
pub fn apply_organization_plan(
    plan: &OrganizationPlan,
    catalog: &CatalogDb,
    description: &str,
) -> Result<ApplyPlanReport> {
    let mut moved_ops: Vec<(PathBuf, PathBuf, Option<PathBuf>)> = Vec::new();
    let mut skipped_conflicts = 0usize;
    let mut skipped_already_ok = 0usize;

    for op in &plan.operations {
        if op.already_organized {
            skipped_already_ok += 1;
            continue;
        }
        if op.conflict || op.dst_path.exists() {
            skipped_conflicts += 1;
            continue;
        }

        let dst_parent = op.dst_path.parent().ok_or_else(|| {
            CoreError::InvalidInput("Caminho de destino sem diretório pai.".into())
        })?;
        let created_dir = if !dst_parent.exists() {
            fs::create_dir_all(dst_parent).map_err(|source| CoreError::Io {
                path: dst_parent.to_path_buf(),
                source,
            })?;
            Some(dst_parent.to_path_buf())
        } else {
            None
        };

        // Move via rename; fallback para copy+remove caso cruze volumes.
        if fs::rename(&op.src_path, &op.dst_path).is_err() {
            fs::copy(&op.src_path, &op.dst_path).map_err(|source| CoreError::Io {
                path: op.dst_path.clone(),
                source,
            })?;
            fs::remove_file(&op.src_path).map_err(|source| CoreError::Io {
                path: op.src_path.clone(),
                source,
            })?;
        }
        let _ = catalog.update_file_path(&op.src_path, &op.dst_path);
        moved_ops.push((op.src_path.clone(), op.dst_path.clone(), created_dir));
    }

    let batch_id = if moved_ops.is_empty() {
        None
    } else {
        Some(catalog.create_undo_batch(description, &moved_ops)?)
    };

    Ok(ApplyPlanReport {
        batch_id,
        moved_count: moved_ops.len(),
        skipped_conflicts,
        skipped_already_ok,
    })
}

/// Reverte um lote de organização previamente aplicado (Undo integral).
pub fn undo_organization_batch(batch_id: i64, catalog: &CatalogDb) -> Result<usize> {
    let ops = catalog.get_undo_ops_reversed(batch_id)?;
    if ops.is_empty() {
        return Err(CoreError::UndoBatchNotFound(batch_id));
    }

    let mut reverted = 0usize;
    for op in ops {
        let src = PathBuf::from(&op.src_path);
        let dst = PathBuf::from(&op.dst_path);
        if !dst.exists() {
            continue;
        }
        if src.exists() {
            return Err(CoreError::DestinationExists(src));
        }
        if let Some(parent) = src.parent() {
            fs::create_dir_all(parent).map_err(|source| CoreError::Io {
                path: parent.to_path_buf(),
                source,
            })?;
        }
        if fs::rename(&dst, &src).is_err() {
            fs::copy(&dst, &src).map_err(|source| CoreError::Io {
                path: src.clone(),
                source,
            })?;
            fs::remove_file(&dst).map_err(|source| CoreError::Io {
                path: dst.clone(),
                source,
            })?;
        }
        let _ = catalog.update_file_path(&dst, &src);
        if let Some(created_dir) = op.created_dir {
            let mut cur = PathBuf::from(created_dir);
            let stop = src.parent().map(Path::to_path_buf);
            // Sobe removendo apenas diretórios que ficaram completamente vazios (nunca remove a raiz da biblioteca).
            for _ in 0..6 {
                if stop.as_deref() == Some(cur.as_path()) {
                    break;
                }
                if fs::remove_dir(&cur).is_err() {
                    break;
                }
                match cur.parent() {
                    Some(p) => cur = p.to_path_buf(),
                    None => break,
                }
            }
        }
        reverted += 1;
    }

    catalog.mark_undo_batch_done(batch_id)?;
    Ok(reverted)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf_forensics::create_synthetic_pdf;
    use tempfile::tempdir;

    #[test]
    fn dry_run_nao_altera_disco_e_undo_reverte_100() {
        let dir = tempdir().unwrap();
        let src = dir.path().join("cajetanus_in_summam_tom_I_1540.pdf");
        create_synthetic_pdf(&src, Some("Cajetanus")).unwrap();

        let onom = OnomasticsEngine::embedded();
        let rules = TaxonomyRules::embedded();
        let db = CatalogDb::open_in_memory().unwrap();

        let plan = plan_organization(dir.path(), std::slice::from_ref(&src), &onom, &rules);
        assert_eq!(plan.actionable_count, 1);
        assert_eq!(plan.conflicts_count, 0);
        // Dry-run não deve ter movido nada
        assert!(src.exists());
        let expected_dst = plan.operations[0].dst_path.clone();
        assert!(!expected_dst.exists());
        assert!(expected_dst.to_string_lossy().contains("Caetano"));

        let applied = apply_organization_plan(&plan, &db, "Teste organizacao").unwrap();
        assert_eq!(applied.moved_count, 1);
        assert!(!src.exists());
        assert!(expected_dst.exists());

        let batch_id = applied.batch_id.unwrap();
        let reverted = undo_organization_batch(batch_id, &db).unwrap();
        assert_eq!(reverted, 1);
        assert!(src.exists());
        assert!(!expected_dst.exists());
    }

    #[test]
    fn conflito_e_preservado_sem_sobrescrever() {
        let dir = tempdir().unwrap();
        let src = dir.path().join("cajetanus_in_summam_tom_I_1540.pdf");
        create_synthetic_pdf(&src, Some("Cajetanus")).unwrap();

        let onom = OnomasticsEngine::embedded();
        let rules = TaxonomyRules::embedded();
        let db = CatalogDb::open_in_memory().unwrap();

        let plan1 = plan_organization(dir.path(), std::slice::from_ref(&src), &onom, &rules);
        let dst = plan1.operations[0].dst_path.clone();
        std::fs::create_dir_all(dst.parent().unwrap()).unwrap();
        std::fs::write(&dst, b"CONTEUDO_ORIGINAL_PROTEGIDO").unwrap();

        let plan2 = plan_organization(dir.path(), std::slice::from_ref(&src), &onom, &rules);
        assert_eq!(plan2.conflicts_count, 1);
        assert_eq!(plan2.actionable_count, 0);

        let rep = apply_organization_plan(&plan2, &db, "Teste conflito").unwrap();
        assert_eq!(rep.moved_count, 0);
        assert_eq!(rep.skipped_conflicts, 1);
        assert!(src.exists());
        assert_eq!(std::fs::read(&dst).unwrap(), b"CONTEUDO_ORIGINAL_PROTEGIDO");
    }
}
