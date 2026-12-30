//! Catálogo local ACID em **Rust puro** (`redb`) com busca textual normalizada instantânea,
//! deduplicação SHA-256, histórico de Undo reversível e log de auditoria da IA.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use chrono::Utc;
use redb::{Database, ReadableTable, TableDefinition};
use serde::{Deserialize, Serialize};

use crate::error::{CoreError, Result};
use crate::onomastics::normalize_text;
use crate::pdf_forensics::PdfAuditReport;

const FILES_TABLE: TableDefinition<&str, &str> = TableDefinition::new("local_files");
const UNDO_BATCHES_TABLE: TableDefinition<i64, &str> = TableDefinition::new("undo_batches");
const AI_AUDIT_TABLE: TableDefinition<i64, &str> = TableDefinition::new("ai_audit_log");
const META_TABLE: TableDefinition<&str, i64> = TableDefinition::new("meta_counters");

/// Registro indexado de um arquivo PDF local.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalFileRecord {
    pub id: i64,
    pub path: String,
    pub sha256: String,
    pub size_bytes: u64,
    pub page_count: u32,
    pub words_per_page: f32,
    pub classification: String,
    pub author: String,
    pub title: String,
    pub school: String,
    pub edition: String,
    pub year: Option<u16>,
    pub division_code: String,
    pub updated_at: String,
}

/// Operação registrada para reversão (Undo).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UndoOperation {
    pub id: i64,
    pub batch_id: i64,
    pub src_path: String,
    pub dst_path: String,
    pub created_dir: Option<String>,
}

/// Resumo de um lote de organização aplicável/reversível.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UndoBatchSummary {
    pub id: i64,
    pub description: String,
    pub op_count: usize,
    pub created_at: String,
    pub undone: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredUndoBatch {
    id: i64,
    description: String,
    created_at: String,
    undone: bool,
    ops: Vec<UndoOperation>,
}

/// Registro de auditoria do Agente IA.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiAuditEntry {
    pub id: i64,
    pub tool_name: String,
    pub args_json: String,
    pub result_summary: String,
    pub approved_by_user: bool,
    pub created_at: String,
}

/// Repositório ACID embarcado em Rust puro (`redb`).
pub struct CatalogDb {
    db: Database,
}

fn map_db_err<E: std::fmt::Display>(err: E) -> CoreError {
    CoreError::Database(err.to_string())
}

impl CatalogDb {
    /// Abre ou cria o banco de catálogo em disco.
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|source| CoreError::Io {
                path: parent.to_path_buf(),
                source,
            })?;
        }
        let db = Database::create(path).map_err(map_db_err)?;
        let catalog = Self { db };
        catalog.init_tables()?;
        Ok(catalog)
    }

    /// Abre um banco em memória (ideal para testes rápidos e isolados).
    pub fn open_in_memory() -> Result<Self> {
        let backend = redb::backends::InMemoryBackend::new();
        let db = Database::builder()
            .create_with_backend(backend)
            .map_err(map_db_err)?;
        let catalog = Self { db };
        catalog.init_tables()?;
        Ok(catalog)
    }

    fn init_tables(&self) -> Result<()> {
        let write_txn = self.db.begin_write().map_err(map_db_err)?;
        {
            let _ = write_txn.open_table(FILES_TABLE).map_err(map_db_err)?;
            let _ = write_txn
                .open_table(UNDO_BATCHES_TABLE)
                .map_err(map_db_err)?;
            let _ = write_txn.open_table(AI_AUDIT_TABLE).map_err(map_db_err)?;
            let _ = write_txn.open_table(META_TABLE).map_err(map_db_err)?;
        }
        write_txn.commit().map_err(map_db_err)?;
        Ok(())
    }

    fn next_counter(table: &mut redb::Table<&str, i64>, key: &str) -> Result<i64> {
        let cur = table
            .get(key)
            .map_err(map_db_err)?
            .map(|v| v.value())
            .unwrap_or(0);
        let next = cur + 1;
        table.insert(key, next).map_err(map_db_err)?;
        Ok(next)
    }

    /// Insere ou atualiza um PDF auditado no catálogo.
    #[allow(clippy::too_many_arguments)]
    pub fn upsert_local_file(
        &self,
        audit: &PdfAuditReport,
        author: &str,
        title: &str,
        school: &str,
        edition: &str,
        year: Option<u16>,
        division_code: &str,
    ) -> Result<()> {
        let path_key = audit.path.to_string_lossy().into_owned();
        let write_txn = self.db.begin_write().map_err(map_db_err)?;
        {
            let existing_id = {
                let files = write_txn.open_table(FILES_TABLE).map_err(map_db_err)?;
                let found = files
                    .get(path_key.as_str())
                    .map_err(map_db_err)?
                    .and_then(|v| serde_json::from_str::<LocalFileRecord>(v.value()).ok())
                    .map(|r| r.id);
                found
            };
            let id = match existing_id {
                Some(i) => i,
                None => {
                    let mut meta = write_txn.open_table(META_TABLE).map_err(map_db_err)?;
                    Self::next_counter(&mut meta, "local_files_seq")?
                }
            };
            let rec = LocalFileRecord {
                id,
                path: path_key.clone(),
                sha256: audit.sha256.clone(),
                size_bytes: audit.size_bytes,
                page_count: audit.page_count,
                words_per_page: audit.words_per_page,
                classification: format!("{:?}", audit.classification),
                author: author.to_string(),
                title: title.to_string(),
                school: school.to_string(),
                edition: edition.to_string(),
                year,
                division_code: division_code.to_string(),
                updated_at: Utc::now().to_rfc3339(),
            };
            let json = serde_json::to_string(&rec)?;
            let mut files = write_txn.open_table(FILES_TABLE).map_err(map_db_err)?;
            files
                .insert(path_key.as_str(), json.as_str())
                .map_err(map_db_err)?;
        }
        write_txn.commit().map_err(map_db_err)?;
        Ok(())
    }

    /// Atualiza o caminho de um arquivo movido/renomeado.
    pub fn update_file_path(&self, old_path: &Path, new_path: &Path) -> Result<()> {
        let old_key = old_path.to_string_lossy().into_owned();
        let new_key = new_path.to_string_lossy().into_owned();
        let write_txn = self.db.begin_write().map_err(map_db_err)?;
        {
            let mut files = write_txn.open_table(FILES_TABLE).map_err(map_db_err)?;
            let existing = files
                .remove(old_key.as_str())
                .map_err(map_db_err)?
                .and_then(|v| serde_json::from_str::<LocalFileRecord>(v.value()).ok());
            if let Some(mut rec) = existing {
                rec.path = new_key.clone();
                rec.updated_at = Utc::now().to_rfc3339();
                let json = serde_json::to_string(&rec)?;
                files
                    .insert(new_key.as_str(), json.as_str())
                    .map_err(map_db_err)?;
            }
        }
        write_txn.commit().map_err(map_db_err)?;
        Ok(())
    }

    /// Busca textual instantânea normalizada (sem diacríticos, prefixos e relevância).
    pub fn search_fts(&self, query: &str, limit: usize) -> Result<Vec<LocalFileRecord>> {
        let all = self.list_all(usize::MAX)?;
        let norm_q = normalize_text(query);
        if norm_q.is_empty() {
            return Ok(all.into_iter().take(limit).collect());
        }
        let tokens: Vec<&str> = norm_q.split_whitespace().collect();

        let mut scored: Vec<(usize, LocalFileRecord)> = Vec::new();
        for rec in all {
            let haystack = normalize_text(&format!(
                "{} {} {} {} {} {}",
                rec.author, rec.title, rec.school, rec.edition, rec.division_code, rec.path
            ));
            let author_norm = normalize_text(&rec.author);
            let title_norm = normalize_text(&rec.title);

            let mut score = 0usize;
            let mut matched_all = true;
            for tok in &tokens {
                if haystack.contains(tok) {
                    score += 1;
                    if author_norm.contains(tok) {
                        score += 3;
                    }
                    if title_norm.contains(tok) {
                        score += 2;
                    }
                } else {
                    matched_all = false;
                    break;
                }
            }
            if matched_all {
                scored.push((score, rec));
            }
        }
        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.author.cmp(&b.1.author)));
        Ok(scored.into_iter().take(limit).map(|(_, r)| r).collect())
    }

    /// Lista os registros do catálogo ordenados por autor/título/volume.
    pub fn list_all(&self, limit: usize) -> Result<Vec<LocalFileRecord>> {
        let read_txn = self.db.begin_read().map_err(map_db_err)?;
        let table = read_txn.open_table(FILES_TABLE).map_err(map_db_err)?;
        let mut out = Vec::new();
        for item in table.iter().map_err(map_db_err)? {
            let (_, val) = item.map_err(map_db_err)?;
            if let Ok(rec) = serde_json::from_str::<LocalFileRecord>(val.value()) {
                out.push(rec);
            }
        }
        out.sort_by(|a, b| {
            a.author
                .cmp(&b.author)
                .then_with(|| a.title.cmp(&b.title))
                .then_with(|| a.division_code.cmp(&b.division_code))
        });
        out.truncate(limit);
        Ok(out)
    }

    /// Encontra arquivos duplicados por SHA-256.
    pub fn find_duplicates_by_sha256(&self) -> Result<Vec<(String, Vec<String>)>> {
        let all = self.list_all(usize::MAX)?;
        let mut by_hash: HashMap<String, Vec<String>> = HashMap::new();
        for r in all {
            by_hash.entry(r.sha256).or_default().push(r.path);
        }
        let mut dups: Vec<(String, Vec<String>)> = by_hash
            .into_iter()
            .filter(|(_, paths)| paths.len() > 1)
            .map(|(h, mut paths)| {
                paths.sort();
                (h, paths)
            })
            .collect();
        dups.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(dups)
    }

    /// Verifica se um hash SHA-256 já existe na biblioteca.
    pub fn find_by_sha256(&self, sha256: &str) -> Result<Option<PathBuf>> {
        let all = self.list_all(usize::MAX)?;
        Ok(all
            .into_iter()
            .find(|r| r.sha256 == sha256)
            .map(|r| PathBuf::from(r.path)))
    }

    /// Registra um novo lote de Undo.
    pub fn create_undo_batch(
        &self,
        description: &str,
        ops: &[(PathBuf, PathBuf, Option<PathBuf>)],
    ) -> Result<i64> {
        let write_txn = self.db.begin_write().map_err(map_db_err)?;
        let batch_id = {
            let mut meta = write_txn.open_table(META_TABLE).map_err(map_db_err)?;
            let bid = Self::next_counter(&mut meta, "undo_batches_seq")?;
            let stored_ops: Vec<UndoOperation> = ops
                .iter()
                .enumerate()
                .map(|(idx, (src, dst, created_dir))| UndoOperation {
                    id: (idx as i64) + 1,
                    batch_id: bid,
                    src_path: src.to_string_lossy().into_owned(),
                    dst_path: dst.to_string_lossy().into_owned(),
                    created_dir: created_dir
                        .as_ref()
                        .map(|p| p.to_string_lossy().into_owned()),
                })
                .collect();
            let batch = StoredUndoBatch {
                id: bid,
                description: description.to_string(),
                created_at: Utc::now().to_rfc3339(),
                undone: false,
                ops: stored_ops,
            };
            let json = serde_json::to_string(&batch)?;
            let mut table = write_txn
                .open_table(UNDO_BATCHES_TABLE)
                .map_err(map_db_err)?;
            table.insert(bid, json.as_str()).map_err(map_db_err)?;
            bid
        };
        write_txn.commit().map_err(map_db_err)?;
        Ok(batch_id)
    }

    /// Lista lotes de Undo disponíveis (mais recentes primeiro).
    pub fn list_undo_batches(&self, limit: usize) -> Result<Vec<UndoBatchSummary>> {
        let read_txn = self.db.begin_read().map_err(map_db_err)?;
        let table = read_txn
            .open_table(UNDO_BATCHES_TABLE)
            .map_err(map_db_err)?;
        let mut out = Vec::new();
        for item in table.iter().map_err(map_db_err)? {
            let (_, val) = item.map_err(map_db_err)?;
            if let Ok(b) = serde_json::from_str::<StoredUndoBatch>(val.value()) {
                out.push(UndoBatchSummary {
                    id: b.id,
                    description: b.description,
                    op_count: b.ops.len(),
                    created_at: b.created_at,
                    undone: b.undone,
                });
            }
        }
        out.sort_by_key(|a| std::cmp::Reverse(a.id));
        out.truncate(limit);
        Ok(out)
    }

    /// Obtém as operações de um lote de Undo em ordem inversa (para reversão segura).
    pub fn get_undo_ops_reversed(&self, batch_id: i64) -> Result<Vec<UndoOperation>> {
        let read_txn = self.db.begin_read().map_err(map_db_err)?;
        let table = read_txn
            .open_table(UNDO_BATCHES_TABLE)
            .map_err(map_db_err)?;
        let Some(val) = table.get(batch_id).map_err(map_db_err)? else {
            return Ok(Vec::new());
        };
        let mut batch: StoredUndoBatch = serde_json::from_str(val.value())?;
        batch.ops.reverse();
        Ok(batch.ops)
    }

    /// Marca um lote de Undo como já revertido.
    pub fn mark_undo_batch_done(&self, batch_id: i64) -> Result<()> {
        let write_txn = self.db.begin_write().map_err(map_db_err)?;
        {
            let mut table = write_txn
                .open_table(UNDO_BATCHES_TABLE)
                .map_err(map_db_err)?;
            let existing = table
                .get(batch_id)
                .map_err(map_db_err)?
                .and_then(|v| serde_json::from_str::<StoredUndoBatch>(v.value()).ok());
            if let Some(mut batch) = existing {
                batch.undone = true;
                let json = serde_json::to_string(&batch)?;
                table.insert(batch_id, json.as_str()).map_err(map_db_err)?;
            }
        }
        write_txn.commit().map_err(map_db_err)?;
        Ok(())
    }

    /// Retorna o ID do último lote de Undo ainda ativo.
    pub fn latest_active_undo_batch_id(&self) -> Result<Option<i64>> {
        let batches = self.list_undo_batches(100)?;
        Ok(batches.into_iter().find(|b| !b.undone).map(|b| b.id))
    }

    /// Registra uma ação do Agente IA no log de auditoria.
    pub fn log_ai_action(
        &self,
        tool_name: &str,
        args_json: &str,
        result_summary: &str,
        approved_by_user: bool,
    ) -> Result<()> {
        let write_txn = self.db.begin_write().map_err(map_db_err)?;
        {
            let mut meta = write_txn.open_table(META_TABLE).map_err(map_db_err)?;
            let id = Self::next_counter(&mut meta, "ai_audit_seq")?;
            let entry = AiAuditEntry {
                id,
                tool_name: tool_name.to_string(),
                args_json: args_json.to_string(),
                result_summary: result_summary.to_string(),
                approved_by_user,
                created_at: Utc::now().to_rfc3339(),
            };
            let json = serde_json::to_string(&entry)?;
            let mut table = write_txn.open_table(AI_AUDIT_TABLE).map_err(map_db_err)?;
            table.insert(id, json.as_str()).map_err(map_db_err)?;
        }
        write_txn.commit().map_err(map_db_err)?;
        Ok(())
    }

    /// Lê os registros mais recentes do log de auditoria da IA.
    pub fn list_ai_audit(&self, limit: usize) -> Result<Vec<AiAuditEntry>> {
        let read_txn = self.db.begin_read().map_err(map_db_err)?;
        let table = read_txn.open_table(AI_AUDIT_TABLE).map_err(map_db_err)?;
        let mut out = Vec::new();
        for item in table.iter().map_err(map_db_err)? {
            let (_, val) = item.map_err(map_db_err)?;
            if let Ok(entry) = serde_json::from_str::<AiAuditEntry>(val.value()) {
                out.push(entry);
            }
        }
        out.sort_by_key(|a| std::cmp::Reverse(a.id));
        out.truncate(limit);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf_forensics::{audit_pdf, create_synthetic_pdf};
    use tempfile::tempdir;

    #[test]
    fn busca_normalizada_e_deteccao_duplicatas_funcionam() {
        let dir = tempdir().unwrap();
        let p1 = dir.path().join("caetano1.pdf");
        let p2 = dir.path().join("caetano2.pdf");
        create_synthetic_pdf(&p1, Some("Cajetanus De Nominum Analogia")).unwrap();
        std::fs::copy(&p1, &p2).unwrap();

        let a1 = audit_pdf(&p1).unwrap();
        let a2 = audit_pdf(&p2).unwrap();

        let db = CatalogDb::open_in_memory().unwrap();
        db.upsert_local_file(
            &a1,
            "Tomás de Vio Caetano",
            "De Nominum Analogia",
            "Tomismo",
            "Romae",
            Some(1506),
            "",
        )
        .unwrap();
        db.upsert_local_file(
            &a2,
            "Tomás de Vio Caetano",
            "De Nominum Analogia",
            "Tomismo",
            "Romae",
            Some(1506),
            "",
        )
        .unwrap();

        let hits = db.search_fts("caetano analogia", 10).unwrap();
        assert_eq!(hits.len(), 2);

        let dups = db.find_duplicates_by_sha256().unwrap();
        assert_eq!(dups.len(), 1);
        assert_eq!(dups[0].1.len(), 2);
    }

    #[test]
    fn log_auditoria_ia_e_undo_persistem() {
        let db = CatalogDb::open_in_memory().unwrap();
        db.log_ai_action(
            "buscar_acervos_pdf",
            "{\"q\":\"Caetano\"}",
            "12 itens",
            false,
        )
        .unwrap();
        let logs = db.list_ai_audit(10).unwrap();
        assert_eq!(logs.len(), 1);
        assert_eq!(logs[0].tool_name, "buscar_acervos_pdf");

        let bid = db
            .create_undo_batch(
                "Teste",
                &[(PathBuf::from("a.pdf"), PathBuf::from("b.pdf"), None)],
            )
            .unwrap();
        assert_eq!(db.latest_active_undo_batch_id().unwrap(), Some(bid));
        db.mark_undo_batch_done(bid).unwrap();
        assert_eq!(db.latest_active_undo_batch_id().unwrap(), None);
    }
}
