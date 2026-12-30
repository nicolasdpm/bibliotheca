//! Downloader concorrente de PDFs com retomada HTTP `Range` (`.part`),
//! rate-limit educado por domínio, cancelamento e auditoria forense automática.

use std::collections::HashMap;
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

/// Coordenador concorrente de downloads com limite global e por domínio.
#[derive(Clone)]
pub struct BatchDownloader {
    client: Client,
    global_sem: Arc<Semaphore>,
    domain_sems: Arc<Mutex<HashMap<String, Arc<Semaphore>>>>,
    max_per_domain: usize,
}

impl BatchDownloader {
    pub fn new(client: Client, max_concurrent: usize, max_per_domain: usize) -> Self {
        Self {
            client,
            global_sem: Arc::new(Semaphore::new(max_concurrent.max(1))),
            domain_sems: Arc::new(Mutex::new(HashMap::new())),
            max_per_domain: max_per_domain.max(1),
        }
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

    /// Executa um único download com suporte a retomada HTTP `Range` via arquivo `.part`.
    pub async fn download_one(
        &self,
        task: DownloadTask,
        events: Option<&mpsc::UnboundedSender<DownloadEvent>>,
    ) -> Result<PdfAuditReport> {
        if task.cancel.load(Ordering::Relaxed) {
            if let Some(tx) = events {
                let _ = tx.send(DownloadEvent::Cancelado {
                    id: task.id.clone(),
                });
            }
            return Err(SourceError::Cancelled);
        }

        let _global_permit = self
            .global_sem
            .acquire()
            .await
            .expect("semáforo global fechado");
        let dom_sem = self.domain_semaphore(&task.url).await;
        let _dom_permit = dom_sem
            .acquire()
            .await
            .expect("semáforo de domínio fechado");

        if let Some(parent) = task.destination.parent() {
            fs::create_dir_all(parent)
                .await
                .map_err(|source| SourceError::Io {
                    path: parent.to_path_buf(),
                    source,
                })?;
        }

        let part_path = part_file_path(&task.destination);
        let existing_bytes = fs::metadata(&part_path).await.map(|m| m.len()).unwrap_or(0);

        let mut attempt = 0u32;
        let max_attempts = 3u32;
        let resp = loop {
            attempt += 1;
            let mut req = self.client.get(&task.url);
            if existing_bytes > 0 {
                req = req.header(RANGE, format!("bytes={existing_bytes}-"));
            }
            match req.send().await {
                Ok(r) => break r,
                Err(e) if attempt < max_attempts => {
                    tokio::time::sleep(Duration::from_millis(400 * u64::from(attempt))).await;
                    let _ = e;
                    continue;
                }
                Err(source) => {
                    let err = SourceError::Http {
                        source_name: task.label.clone(),
                        source,
                    };
                    if let Some(tx) = events {
                        let _ = tx.send(DownloadEvent::Erro {
                            id: task.id.clone(),
                            message: err.to_string(),
                        });
                    }
                    return Err(err);
                }
            }
        };

        let status = resp.status();
        let resumed = status == StatusCode::PARTIAL_CONTENT && existing_bytes > 0;
        let mut downloaded_bytes = if resumed { existing_bytes } else { 0 };

        if !status.is_success() {
            let msg = format!("Servidor retornou status HTTP {status}");
            if let Some(tx) = events {
                let _ = tx.send(DownloadEvent::Erro {
                    id: task.id.clone(),
                    message: msg.clone(),
                });
            }
            return Err(SourceError::Parse {
                source_name: task.label,
                message: msg,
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
                if let Some(tx) = events {
                    let _ = tx.send(DownloadEvent::Cancelado {
                        id: task.id.clone(),
                    });
                }
                return Err(SourceError::Cancelled);
            }
            let chunk = chunk_res.map_err(|source| SourceError::Http {
                source_name: task.label.clone(),
                source,
            })?;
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

        // Move atomic `.part` -> `.pdf` final
        if task.destination.exists() {
            let _ = fs::remove_file(&task.destination).await;
        }
        fs::rename(&part_path, &task.destination)
            .await
            .map_err(|source| SourceError::Io {
                path: task.destination.clone(),
                source,
            })?;

        let dst_clone = task.destination.clone();
        let audit = tokio::task::spawn_blocking(move || audit_pdf(&dst_clone))
            .await
            .map_err(|e| SourceError::Parse {
                source_name: task.label.clone(),
                message: format!("Falha interna ao auditar PDF: {e}"),
            })??;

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
