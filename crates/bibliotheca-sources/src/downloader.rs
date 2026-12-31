//! Downloader concorrente de PDFs com:
//! - Retomada HTTP `Range` (`.part`) e recuperação automática de HTTP `416`;
//! - Bloqueio por destino evitando corrida de dois downloads no mesmo `.part`;
//! - Validação de magic bytes `%PDF-` e `audit_pdf` **antes** de substituir um arquivo existente;
//! - Rate-limit educado por domínio, cancelamento rechecado em todas as etapas;
//! - Emissão garantida de `DownloadEvent::Erro` em qualquer falha não-cancelada;
//! - Fallback para `resolve_best_pdf_url` quando URLs padrão do Internet Archive retornam 404.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use bibliotheca_core::pdf_forensics::{audit_pdf, PdfAuditReport};
use futures_util::StreamExt;
use reqwest::header::{CONTENT_RANGE, RANGE};
use reqwest::{Client, StatusCode};
use tokio::fs::{self, OpenOptions};
use tokio::io::AsyncWriteExt;
use tokio::sync::{mpsc, Mutex, Semaphore};
use url::Url;

use crate::models::{Result, SourceError};

/// Tarefa individual de download de PDF.
#[derive(Debug, Clone)]
pub struct DownloadTask {
    pub id: String,
    pub label: String,
    pub url: String,
    pub destination: PathBuf,
    pub cancel: Arc<AtomicBool>,
}

/// Estado em tempo real emitido para a GUI e CLI.
#[derive(Debug, Clone)]
pub enum DownloadEvent {
    Iniciado {
        id: String,
        label: String,
        total_bytes: Option<u64>,
        resumed_from: u64,
    },
    Progresso {
        id: String,
        downloaded_bytes: u64,
        total_bytes: Option<u64>,
        bytes_per_sec: f64,
    },
    Concluido {
        id: String,
        path: PathBuf,
        audit: Box<PdfAuditReport>,
    },
    Cancelado {
        id: String,
    },
    Erro {
        id: String,
        message: String,
    },
}

/// Coordenador concorrente de downloads com limite global, por domínio e trava por destino.
#[derive(Clone)]
pub struct BatchDownloader {
    client: Client,
    global_sem: Arc<Semaphore>,
    domain_sems: Arc<Mutex<HashMap<String, Arc<Semaphore>>>>,
    active_destinations: Arc<Mutex<HashSet<PathBuf>>>,
    max_per_domain: usize,
    enforce_public_pdf_policy: bool,
}

struct DestinationGuard {
    set: Arc<Mutex<HashSet<PathBuf>>>,
    path: PathBuf,
}

impl Drop for DestinationGuard {
    fn drop(&mut self) {
        let set = self.set.clone();
        let path = self.path.clone();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                set.lock().await.remove(&path);
            });
        }
    }
}

impl BatchDownloader {
    pub fn new(client: Client, max_concurrent: usize, max_per_domain: usize) -> Self {
        Self {
            client,
            global_sem: Arc::new(Semaphore::new(max_concurrent.max(1))),
            domain_sems: Arc::new(Mutex::new(HashMap::new())),
            active_destinations: Arc::new(Mutex::new(HashSet::new())),
            max_per_domain: max_per_domain.max(1),
            enforce_public_pdf_policy: true,
        }
    }

    /// Permite hosts locais (`127.0.0.1`) exclusivamente em testes automatizados (`wiremock`).
    pub fn allow_local_hosts_for_tests(mut self) -> Self {
        self.enforce_public_pdf_policy = false;
        self
    }

    pub fn client(&self) -> Client {
        self.client.clone()
    }

    async fn domain_semaphore(&self, url: &str) -> Arc<Semaphore> {
        let host = Url::parse(url)
            .ok()
            .and_then(|u| u.host_str().map(str::to_string))
            .unwrap_or_else(|| "default".into());
        let mut guard = self.domain_sems.lock().await;
        guard
            .entry(host)
            .or_insert_with(|| Arc::new(Semaphore::new(self.max_per_domain)))
            .clone()
    }

    /// Executa um único download garantindo emissão de `Erro`/`Cancelado`/`Concluido`.
    pub async fn download_one(
        &self,
        task: DownloadTask,
        events: Option<&mpsc::UnboundedSender<DownloadEvent>>,
    ) -> Result<PdfAuditReport> {
        let res = self.download_one_inner(&task, events).await;
        match &res {
            Err(SourceError::Cancelled) => {
                if let Some(tx) = events {
                    let _ = tx.send(DownloadEvent::Cancelado {
                        id: task.id.clone(),
                    });
                }
            }
            Err(e) => {
                if let Some(tx) = events {
                    let _ = tx.send(DownloadEvent::Erro {
                        id: task.id.clone(),
                        message: e.to_string(),
                    });
                }
            }
            Ok(_) => {}
        }
        res
    }

    async fn download_one_inner(
        &self,
        task: &DownloadTask,
        events: Option<&mpsc::UnboundedSender<DownloadEvent>>,
    ) -> Result<PdfAuditReport> {
        if task.cancel.load(Ordering::Relaxed) {
            return Err(SourceError::Cancelled);
        }

        if self.enforce_public_pdf_policy {
            if !crate::sources::is_safe_public_http_url(&task.url) {
                return Err(SourceError::InvalidUrl(
                    "Apenas URLs públicas HTTP(S) são permitidas (bloqueado loopback/IP privado)."
                        .into(),
                ));
            }
            let is_pdf_dst = task
                .destination
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("pdf"));
            if !is_pdf_dst {
                return Err(SourceError::InvalidUrl(
                    "O destino do download deve terminar com a extensão .pdf.".into(),
                ));
            }
        }

        // Evita corrida de dois downloads simultâneos gravando o mesmo `.part`.
        {
            let mut active = self.active_destinations.lock().await;
            if !active.insert(task.destination.clone()) {
                return Err(SourceError::Parse {
                    source_name: task.label.clone(),
                    message: "Já existe um download em andamento para este mesmo destino.".into(),
                });
            }
        }
        let _dst_guard = DestinationGuard {
            set: self.active_destinations.clone(),
            path: task.destination.clone(),
        };

        let _global_permit = self
            .global_sem
            .acquire()
            .await
            .map_err(|_| SourceError::Cancelled)?;
        if task.cancel.load(Ordering::Relaxed) {
            return Err(SourceError::Cancelled);
        }

        let dom_sem = self.domain_semaphore(&task.url).await;
        let _dom_permit = dom_sem
            .acquire()
            .await
            .map_err(|_| SourceError::Cancelled)?;
        if task.cancel.load(Ordering::Relaxed) {
            return Err(SourceError::Cancelled);
        }

        if let Some(parent) = task.destination.parent() {
            fs::create_dir_all(parent)
                .await
                .map_err(|source| SourceError::Io {
                    path: parent.to_path_buf(),
                    source,
                })?;
        }

        let part_path = part_file_path(&task.destination);
        let mut existing_bytes = fs::metadata(&part_path).await.map(|m| m.len()).unwrap_or(0);

        let mut active_url = task.url.clone();
        let mut attempt = 0u32;
        let max_attempts = 3u32;
        let mut tried_ia_fallback = false;
        let mut tried_416_reset = false;

        let resp = loop {
            if task.cancel.load(Ordering::Relaxed) {
                return Err(SourceError::Cancelled);
            }
            attempt += 1;
            let mut req = self.client.get(&active_url);
            if active_url.contains("ws-export.wmcloud.org") {
                req = req.timeout(Duration::from_secs(18));
            }
            if existing_bytes > 0 && !tried_ia_fallback {
                req = req.header(RANGE, format!("bytes={existing_bytes}-"));
            }
            match req.send().await {
                Ok(r) if r.status() == StatusCode::RANGE_NOT_SATISFIABLE && !tried_416_reset => {
                    tried_416_reset = true;
                    existing_bytes = 0;
                    let _ = fs::remove_file(&part_path).await;
                    attempt = 0;
                    continue;
                }
                Ok(r)
                    if r.status() == StatusCode::NOT_FOUND
                        && !tried_ia_fallback
                        && active_url.contains("archive.org/download/") =>
                {
                    tried_ia_fallback = true;
                    if let Some(ia_id) = extract_ia_identifier(&active_url) {
                        if let Ok(Some(better)) =
                            crate::sources::internet_archive::resolve_best_pdf_url(
                                &self.client,
                                &ia_id,
                            )
                            .await
                        {
                            if better != active_url {
                                active_url = better;
                                existing_bytes = 0;
                                let _ = fs::remove_file(&part_path).await;
                                attempt = 0;
                                continue;
                            }
                        }
                    }
                    break r;
                }
                Ok(r) => break r,
                Err(source) if attempt < max_attempts => {
                    if task.cancel.load(Ordering::Relaxed) {
                        return Err(SourceError::Cancelled);
                    }
                    tokio::time::sleep(Duration::from_millis(400 * u64::from(attempt))).await;
                    let _ = source;
                    continue;
                }
                Err(source) => {
                    return Err(SourceError::http(&task.label, source));
                }
            }
        };

        let status = resp.status();
        let resumed = status == StatusCode::PARTIAL_CONTENT && existing_bytes > 0;
        let mut downloaded_bytes = if resumed { existing_bytes } else { 0 };

        if !status.is_success() {
            return Err(SourceError::Parse {
                source_name: task.label.clone(),
                message: format!("Servidor retornou status HTTP {status}"),
            });
        }

        let total_bytes = if resumed {
            resp.headers()
                .get(CONTENT_RANGE)
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.rsplit('/').next())
                .and_then(|n| n.parse::<u64>().ok())
                .or_else(|| resp.content_length().map(|c| c + existing_bytes))
        } else {
            resp.content_length()
        };

        if let Some(tx) = events {
            let _ = tx.send(DownloadEvent::Iniciado {
                id: task.id.clone(),
                label: task.label.clone(),
                total_bytes,
                resumed_from: downloaded_bytes,
            });
        }

        let mut file = if resumed {
            OpenOptions::new()
                .create(true)
                .append(true)
                .open(&part_path)
                .await
        } else {
            OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(&part_path)
                .await
        }
        .map_err(|source| SourceError::Io {
            path: part_path.clone(),
            source,
        })?;

        let started = Instant::now();
        let mut last_emit = Instant::now();
        let mut stream = resp.bytes_stream();

        while let Some(chunk_res) = stream.next().await {
            if task.cancel.load(Ordering::Relaxed) {
                drop(file);
                return Err(SourceError::Cancelled);
            }
            let chunk = chunk_res.map_err(|source| SourceError::http(&task.label, source))?;
            file.write_all(&chunk)
                .await
                .map_err(|source| SourceError::Io {
                    path: part_path.clone(),
                    source,
                })?;
            downloaded_bytes += chunk.len() as u64;

            if let Some(tx) = events {
                if last_emit.elapsed() >= Duration::from_millis(120) {
                    let elapsed = started.elapsed().as_secs_f64().max(0.001);
                    let speed =
                        (downloaded_bytes.saturating_sub(if resumed { existing_bytes } else { 0 }))
                            as f64
                            / elapsed;
                    let _ = tx.send(DownloadEvent::Progresso {
                        id: task.id.clone(),
                        downloaded_bytes,
                        total_bytes,
                        bytes_per_sec: speed,
                    });
                    last_emit = Instant::now();
                }
            }
        }

        file.flush().await.map_err(|source| SourceError::Io {
            path: part_path.clone(),
            source,
        })?;
        drop(file);

        // Valida magic bytes `%PDF-` e roda auditoria ANTES de substituir qualquer arquivo existente.
        let header_ok = tokio::fs::read(&part_path)
            .await
            .map(|bytes| bytes.len() >= 5 && bytes.starts_with(b"%PDF-"))
            .unwrap_or(false);
        if !header_ok {
            let _ = fs::remove_file(&part_path).await;
            return Err(SourceError::Parse {
                source_name: task.label.clone(),
                message:
                    "Arquivo baixado não é um PDF válido (possível página HTML de erro/CAPTCHA)."
                        .into(),
            });
        }

        let part_for_audit = part_path.clone();
        let mut audit = tokio::task::spawn_blocking(move || audit_pdf(&part_for_audit))
            .await
            .map_err(|e| SourceError::Parse {
                source_name: task.label.clone(),
                message: format!("Falha interna ao auditar PDF: {e}"),
            })??;

        // Somente agora substitui atomicamente o destino.
        if task.destination.exists() {
            fs::remove_file(&task.destination)
                .await
                .map_err(|source| SourceError::Io {
                    path: task.destination.clone(),
                    source,
                })?;
        }
        fs::rename(&part_path, &task.destination)
            .await
            .map_err(|source| SourceError::Io {
                path: task.destination.clone(),
                source,
            })?;
        audit.path = task.destination.clone();

        if let Some(tx) = events {
            let _ = tx.send(DownloadEvent::Concluido {
                id: task.id.clone(),
                path: task.destination.clone(),
                audit: Box::new(audit.clone()),
            });
        }
        Ok(audit)
    }
}

fn part_file_path(dst: &Path) -> PathBuf {
    let mut name = dst.file_name().unwrap_or_default().to_os_string();
    name.push(".part");
    dst.with_file_name(name)
}

fn extract_ia_identifier(url: &str) -> Option<String> {
    let rest = url.split("archive.org/download/").nth(1)?;
    let id = rest.split('/').next()?;
    if id.is_empty() {
        None
    } else {
        Some(id.to_string())
    }
}
