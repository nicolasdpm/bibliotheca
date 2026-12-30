//! Tipos de erro unificados do núcleo `bibliotheca-core`.

use std::path::PathBuf;
use thiserror::Error;

/// Erro principal retornado pelas operações determinísticas do Bibliotheca.
#[derive(Debug, Error)]
pub enum CoreError {
    #[error("Erro de E/S ao acessar '{path}': {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("Erro de banco de dados local (redb): {0}")]
    Database(String),

    #[error("Erro ao processar TOML: {0}")]
    TomlDecode(#[from] toml::de::Error),

    #[error("Erro ao serializar TOML: {0}")]
    TomlEncode(#[from] toml::ser::Error),

    #[error("Erro de JSON: {0}")]
    Json(#[from] serde_json::Error),

    #[error("Erro de análise PDF em '{path}': {message}")]
    PdfParse { path: PathBuf, message: String },

    #[error("Erro de renderização PDF (página {page}): {message}")]
    PdfRender { page: usize, message: String },

    #[error("Erro ao acessar o cofre de segredos do sistema: {0}")]
    SecretStore(String),

    #[error("Conflito de destino: o arquivo já existe em '{0}'")]
    DestinationExists(PathBuf),

    #[error("Lote de reversão não encontrado: {0}")]
    UndoBatchNotFound(i64),

    #[error("Operação inválida: {0}")]
    InvalidInput(String),
}

pub type Result<T> = std::result::Result<T, CoreError>;
