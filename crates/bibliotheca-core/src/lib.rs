//! Núcleo determinístico do **Bibliotheca** (100% funcional sem IA).
//!
//! Módulos principais:
//! - `onomastics`: expansão ortográfica/latina multilíngue (160+ autores filosóficos).
//! - `volumes`: conversão de algarismos romanos, divisão `T/V/P/L` e *Gap Report*.
//! - `normalizer`: nomenclatura determinística (`<= 180` caracteres, UTF-8 limpo).
//! - `pdf_forensics`: integridade, `palavras/página`, SHA-256 e metadados Info atômicos.
//! - `pdf_render`: renderização pura em Rust via `hayro` com cache LRU em memória.
//! - `catalog`: banco ACID embarcado em Rust puro (`redb`), busca normalizada, deduplicação e Undo.
//! - `organizer`: roteamento taxonômico com *Dry-Run* obrigatório e *Undo* reversível.
//! - `export`: exportadores BibTeX, RIS, CSV e Markdown.
//! - `config` / `secrets`: preferências TOML e cofre nativo do sistema (`keyring`).

pub mod catalog;
pub mod config;
pub mod error;
pub mod export;
pub mod normalizer;
pub mod onomastics;
pub mod organizer;
pub mod pdf_forensics;
pub mod pdf_render;
pub mod secrets;
pub mod volumes;

pub use catalog::{AiAuditEntry, CatalogDb, LocalFileRecord, UndoBatchSummary};
pub use config::{AiProviderKind, AppConfig, AppTheme, EnabledSources};
pub use error::{CoreError, Result};
pub use export::{export_bibtex, export_csv, export_markdown, export_ris, ExportRecord};
pub use normalizer::{build_normalized_filename, sanitize_component, MAX_FILENAME_CHARS};
pub use onomastics::{normalize_text, AuthorEntry, ExpandedQuery, OnomasticsEngine};
pub use organizer::{
    apply_organization_plan, plan_organization, undo_organization_batch, ApplyPlanReport,
    OrganizationPlan, PlannedFileOp, TaxonomyRules,
};
pub use pdf_forensics::{
    audit_pdf, compute_sha256, read_pdf_metadata, write_pdf_metadata, PdfAuditReport,
    PdfClassification, PdfMetadata, PdfMetadataPatch,
};
pub use pdf_render::{render_pages_as_png, render_pdf_page, PdfRenderer, RenderedPage};
pub use secrets::{
    SecretBackend, SecretStore, KEY_ANTHROPIC, KEY_DPLA, KEY_EUROPEANA, KEY_GOOGLE_AI_STUDIO,
    KEY_GOOGLE_BOOKS, KEY_OPENAI_COMPAT,
};
pub use volumes::{
    analyze_series_gaps, extract_division_and_year, parse_number_or_roman, parse_roman,
    SeriesEntry, SeriesGapReport, VolumeDivision,
};
