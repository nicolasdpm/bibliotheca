//! Configurações persistidas em `%APPDATA%\Bibliotheca\config.toml` (sem segredos em texto puro).

use std::fs;
use std::path::PathBuf;

use directories::ProjectDirs;
use serde::{Deserialize, Serialize};

use crate::error::{CoreError, Result};

/// Tema visual da interface desktop.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AppTheme {
    #[default]
    DarkZed,
    LightPapel,
}

/// Provedor de IA opcional (BYOK).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AiProviderKind {
    #[default]
    GoogleAiStudio,
    OpenAiCompat,
    Anthropic,
}

impl AiProviderKind {
    pub fn label_pt(&self) -> &'static str {
        match self {
            Self::GoogleAiStudio => "Google AI Studio (Gemini)",
            Self::OpenAiCompat => "OpenAI-Compatível (OpenAI/OpenRouter/Groq/Ollama)",
            Self::Anthropic => "Anthropic (Claude)",
        }
    }

    pub fn secret_key_name(&self) -> &'static str {
        match self {
            Self::GoogleAiStudio => "google_ai_studio_api_key",
            Self::OpenAiCompat => "openai_compat_api_key",
            Self::Anthropic => "anthropic_api_key",
        }
    }

    pub fn default_model(&self) -> &'static str {
        match self {
            Self::GoogleAiStudio => "gemini-3.5-flash-lite",
            Self::OpenAiCompat => "gpt-4o-mini",
            Self::Anthropic => "claude-3-5-sonnet-latest",
        }
    }

    pub fn default_base_url(&self) -> &'static str {
        match self {
            Self::GoogleAiStudio => "https://generativelanguage.googleapis.com",
            Self::OpenAiCompat => "https://api.openai.com/v1",
            Self::Anthropic => "https://api.anthropic.com",
        }
    }
}

fn default_true() -> bool {
    true
}

/// Fontes de acervos PDF habilitáveis pelo usuário.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnabledSources {
    pub internet_archive: bool,
    pub gallica: bool,
    pub mdz: bool,
    #[serde(default = "default_true")]
    pub e_rara: bool,
    pub google_books: bool,
    pub open_library: bool,
    pub prdl: bool,
    pub hathitrust: bool,
    #[serde(default = "default_true")]
    pub hal: bool,
    #[serde(default = "default_true")]
    pub openalex: bool,
    #[serde(default = "default_true")]
    pub zenodo: bool,
    #[serde(default = "default_true")]
    pub wikisource: bool,
    pub europeana: bool,
    pub dpla: bool,
}

impl Default for EnabledSources {
    fn default() -> Self {
        Self {
            internet_archive: true,
            gallica: true,
            mdz: true,
            e_rara: true,
            google_books: true,
            open_library: true,
            prdl: true,
            hathitrust: true,
            hal: true,
            openalex: true,
            zenodo: true,
            wikisource: true,
            europeana: true,
            dpla: true,
        }
    }
}

/// Configuração global não-sensível do Bibliotheca.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub library_dir: PathBuf,
    pub theme: AppTheme,
    pub max_concurrent_downloads: usize,
    pub ai_provider: AiProviderKind,
    pub ai_model: String,
    pub ai_base_url: String,
    pub ai_auto_approve_in_library: bool,
    pub ai_vision_enabled: bool,
    pub enabled_sources: EnabledSources,
}

impl Default for AppConfig {
    fn default() -> Self {
        let default_lib = directories::UserDirs::new()
            .and_then(|u| u.document_dir().map(|d| d.join("Bibliotheca")))
            .unwrap_or_else(|| PathBuf::from("./Bibliotheca_Acervo"));
        Self {
            library_dir: default_lib,
            theme: AppTheme::DarkZed,
            max_concurrent_downloads: 3,
            ai_provider: AiProviderKind::GoogleAiStudio,
            ai_model: AiProviderKind::GoogleAiStudio.default_model().to_string(),
            ai_base_url: AiProviderKind::GoogleAiStudio
                .default_base_url()
                .to_string(),
            ai_auto_approve_in_library: false,
            ai_vision_enabled: false,
            enabled_sources: EnabledSources::default(),
        }
    }
}

impl AppConfig {
    /// Retorna o diretório de configuração da aplicação (`%APPDATA%\Bibliotheca` no Windows).
    pub fn config_dir() -> PathBuf {
        ProjectDirs::from("org", "bibliotheca", "Bibliotheca")
            .map(|p| p.config_dir().to_path_buf())
            .unwrap_or_else(|| PathBuf::from(".bibliotheca"))
    }

    pub fn config_file_path() -> PathBuf {
        Self::config_dir().join("config.toml")
    }

    pub fn catalog_db_path() -> PathBuf {
        Self::config_dir().join("catalog.redb")
    }

    pub fn custom_onomastics_path() -> PathBuf {
        Self::config_dir().join("onomastics_custom.toml")
    }

    pub fn custom_taxonomy_path() -> PathBuf {
        Self::config_dir().join("taxonomy_rules.toml")
    }

    /// Carrega a configuração do disco ou devolve padrões caso não exista.
    pub fn load() -> Result<Self> {
        let path = Self::config_file_path();
        if !path.exists() {
            return Ok(Self::default());
        }
        let raw = fs::read_to_string(&path).map_err(|source| CoreError::Io { path, source })?;
        let cfg: Self = toml::from_str(&raw)?;
        Ok(cfg)
    }

    /// Persiste a configuração em TOML limpo (sem chaves de API).
    pub fn save(&self) -> Result<()> {
        let dir = Self::config_dir();
        fs::create_dir_all(&dir).map_err(|source| CoreError::Io {
            path: dir.clone(),
            source,
        })?;
        let path = Self::config_file_path();
        let serialized = toml::to_string_pretty(self)?;
        fs::write(&path, serialized).map_err(|source| CoreError::Io { path, source })?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_config_toml() {
        let cfg = AppConfig::default();
        let raw = toml::to_string_pretty(&cfg).unwrap();
        let back: AppConfig = toml::from_str(&raw).unwrap();
        assert_eq!(back.max_concurrent_downloads, cfg.max_concurrent_downloads);
        assert_eq!(back.theme, cfg.theme);
        assert_eq!(back.ai_provider, cfg.ai_provider);
    }
}
