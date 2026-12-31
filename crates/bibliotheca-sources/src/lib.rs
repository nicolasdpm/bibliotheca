//! Camada de acervos digitais (somente PDF) e download em lote concorrente do **Bibliotheca**.

pub mod aggregator;
pub mod downloader;
pub mod models;
pub mod sources;

pub use aggregator::{
    build_http_client, compute_relevance_score, deduplicate_and_rank, search_all, search_all_smart,
};
pub use downloader::{BatchDownloader, DownloadEvent, DownloadTask};
pub use models::{
    AggregatedSearchResult, DownloadMode, Result, SearchCandidate, SearchOptions, SourceError,
    SourceKind, SourceStatus,
};
