//! Tipos unificados de busca e download (estritamente PDF) para `bibliotheca-sources`.

use std::path::PathBuf;

use bibliotheca_core::volumes::VolumeDivision;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Erro retornado pelos conectores de acervos e pelo downloader concorrente.
#[derive(Debug, Error)]
pub enum SourceError {
    #[error("Erro HTTP ({source_name}): {message}")]
    Http {
        source_name: String,
        message: String,
    },

    #[error("Erro ao interpretar resposta de {source_name}: {message}")]
    Parse {
        source_name: String,
        message: String,
    },

    #[error("Erro de E/S no download em '{path}': {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("Fonte '{0}' requer chave de API configurada no cofre.")]
    MissingApiKey(String),

    #[error("Erro no núcleo: {0}")]
    Core(#[from] bibliotheca_core::CoreError),

    #[error("Download cancelado pelo usuário.")]
    Cancelled,

    #[error("URL inválida: {0}")]
    InvalidUrl(String),
}

impl SourceError {
    /// Remove URL/query string de `reqwest::Error` para evitar vazamento de chaves de API.
    pub fn http(source_name: impl Into<String>, source: reqwest::Error) -> Self {
        Self::Http {
            source_name: source_name.into(),
            message: source.without_url().to_string(),
        }
    }
}

pub type Result<T> = std::result::Result<T, SourceError>;

/// Identificador dos repositórios suportados pelo Bibliotheca (somente PDF).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    InternetArchive,
    Gallica,
    Mdz,
    ERara,
    GoogleBooks,
    OpenLibrary,
    Prdl,
    HathiTrust,
    Hal,
    OpenAlex,
    Zenodo,
    Wikisource,
    Europeana,
    Dpla,
}

impl SourceKind {
    pub fn label_pt(&self) -> &'static str {
        match self {
            Self::InternetArchive => "Internet Archive",
            Self::Gallica => "Gallica BnF",
            Self::Mdz => "MDZ Munique",
            Self::ERara => "e-rara (Suíça)",
            Self::GoogleBooks => "Google Books",
            Self::OpenLibrary => "Open Library",
            Self::Prdl => "PRDL",
            Self::HathiTrust => "HathiTrust",
            Self::Hal => "HAL Aberto",
            Self::OpenAlex => "OpenAlex",
            Self::Zenodo => "Zenodo",
            Self::Wikisource => "Wikisource",
            Self::Europeana => "Europeana",
            Self::Dpla => "DPLA",
        }
    }

    pub fn short_code(&self) -> &'static str {
        match self {
            Self::InternetArchive => "ia",
            Self::Gallica => "gallica",
            Self::Mdz => "mdz",
            Self::ERara => "erara",
            Self::GoogleBooks => "gbooks",
            Self::OpenLibrary => "openlibrary",
            Self::Prdl => "prdl",
            Self::HathiTrust => "hathitrust",
            Self::Hal => "hal",
            Self::OpenAlex => "openalex",
            Self::Zenodo => "zenodo",
            Self::Wikisource => "wikisource",
            Self::Europeana => "europeana",
            Self::Dpla => "dpla",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        match code.trim().to_ascii_lowercase().as_str() {
            "ia" | "archive" | "internet_archive" => Some(Self::InternetArchive),
            "gallica" | "bnf" => Some(Self::Gallica),
            "mdz" | "bsb" | "munique" => Some(Self::Mdz),
            "erara" | "e-rara" | "e_rara" => Some(Self::ERara),
            "gb" | "gbooks" | "google" | "google_books" => Some(Self::GoogleBooks),
            "ol" | "openlibrary" | "open_library" => Some(Self::OpenLibrary),
            "prdl" => Some(Self::Prdl),
            "hathi" | "hathitrust" => Some(Self::HathiTrust),
            "hal" => Some(Self::Hal),
            "openalex" | "oa" => Some(Self::OpenAlex),
            "zenodo" => Some(Self::Zenodo),
            "ws" | "wikisource" => Some(Self::Wikisource),
            "europeana" => Some(Self::Europeana),
            "dpla" => Some(Self::Dpla),
            _ => None,
        }
    }
}

/// Modo de obtenção do PDF retornado pelo repositório.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DownloadMode {
    /// Download HTTP direto em lote (sem CAPTCHA).
    DiretoLote,
    /// Abre visualizador oficial no navegador do usuário (ex.: Google Books com CAPTCHA).
    AssistidoNavegador,
    /// Fonte de referência cruzada para checagem de edições e estrutura de *Opera Omnia*.
    ReferenciaCruzada,
}

impl DownloadMode {
    pub fn label_pt(&self) -> &'static str {
        match self {
            Self::DiretoLote => "Direto",
            Self::AssistidoNavegador => "Assistido",
            Self::ReferenciaCruzada => "Referência",
        }
    }
}

/// Candidato unificado retornado por qualquer conector (sempre PDF ou referência).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchCandidate {
    pub source: SourceKind,
    pub source_id: String,
    pub title: String,
    pub authors: Vec<String>,
    pub year: Option<u16>,
    pub edition_or_place: Option<String>,
    pub language: Option<String>,
    pub page_count: Option<u32>,
    pub division: VolumeDivision,
    pub download_mode: DownloadMode,
    pub pdf_url: Option<String>,
    pub viewer_url: Option<String>,
    pub public_domain: bool,
    pub confidence_score: f32,
    #[serde(default)]
    pub alternate_links: Vec<String>,
}

impl SearchCandidate {
    pub fn primary_author(&self) -> &str {
        self.authors
            .first()
            .map(String::as_str)
            .unwrap_or("Autor Desconhecido")
    }
}

/// Opções de busca multi-repositório.
#[derive(Debug, Clone)]
pub struct SearchOptions {
    pub sources: Vec<SourceKind>,
    pub limit_per_source: usize,
    pub only_direct_pdf: bool,
    pub year_min: Option<u16>,
    pub year_max: Option<u16>,
    pub language_filter: Option<String>,
    pub google_books_api_key: Option<String>,
    pub europeana_api_key: Option<String>,
    pub dpla_api_key: Option<String>,
}

impl Default for SearchOptions {
    fn default() -> Self {
        Self {
            sources: vec![
                SourceKind::InternetArchive,
                SourceKind::Gallica,
                SourceKind::Mdz,
                SourceKind::ERara,
                SourceKind::GoogleBooks,
                SourceKind::OpenLibrary,
                SourceKind::Prdl,
                SourceKind::HathiTrust,
                SourceKind::Hal,
                SourceKind::OpenAlex,
                SourceKind::Zenodo,
                SourceKind::Wikisource,
                SourceKind::Europeana,
                SourceKind::Dpla,
            ],
            limit_per_source: 20,
            only_direct_pdf: false,
            year_min: None,
            year_max: None,
            language_filter: None,
            google_books_api_key: None,
            europeana_api_key: None,
            dpla_api_key: None,
        }
    }
}

/// Status individual retornado por cada repositório em uma busca paralela.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceStatus {
    pub source: SourceKind,
    pub ok: bool,
    pub count: usize,
    pub message: Option<String>,
}

/// Resultado consolidado de uma busca agregada em paralelo.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AggregatedSearchResult {
    pub query: String,
    pub executed_queries: Vec<String>,
    pub candidates: Vec<SearchCandidate>,
    pub source_statuses: Vec<SourceStatus>,
    pub gap_reports: Vec<bibliotheca_core::volumes::SeriesGapReport>,
}
