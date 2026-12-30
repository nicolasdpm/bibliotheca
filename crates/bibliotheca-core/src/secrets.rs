//! Cofre nativo de segredos (`keyring`) para armazenar chaves de API fora de texto puro.

use std::collections::HashMap;
use std::sync::Mutex;

use crate::error::{CoreError, Result};

const SERVICE_NAME: &str = "bibliotheca-desktop";

/// Nomes canônicos das chaves opcionais gerenciadas pelo Bibliotheca.
pub const KEY_GOOGLE_AI_STUDIO: &str = "google_ai_studio_api_key";
pub const KEY_OPENAI_COMPAT: &str = "openai_compat_api_key";
pub const KEY_ANTHROPIC: &str = "anthropic_api_key";
pub const KEY_GOOGLE_BOOKS: &str = "google_books_api_key";
pub const KEY_EUROPEANA: &str = "europeana_api_key";
pub const KEY_DPLA: &str = "dpla_api_key";

/// Abstração para permitir testes isolados em memória sem tocar no cofre do SO.
pub trait SecretBackend: Send + Sync {
    fn get_secret(&self, name: &str) -> Result<Option<String>>;
    fn set_secret(&self, name: &str, value: &str) -> Result<()>;
    fn delete_secret(&self, name: &str) -> Result<()>;
}

/// Implementação nativa usando Windows Credential Manager / macOS Keychain / Secret Service.
pub struct KeyringBackend;

impl SecretBackend for KeyringBackend {
    fn get_secret(&self, name: &str) -> Result<Option<String>> {
        let entry = keyring::Entry::new(SERVICE_NAME, name)
            .map_err(|e| CoreError::SecretStore(e.to_string()))?;
        match entry.get_password() {
            Ok(pw) if !pw.is_empty() => Ok(Some(pw)),
            Ok(_) | Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(CoreError::SecretStore(e.to_string())),
        }
    }

    fn set_secret(&self, name: &str, value: &str) -> Result<()> {
        let entry = keyring::Entry::new(SERVICE_NAME, name)
            .map_err(|e| CoreError::SecretStore(e.to_string()))?;
        if value.trim().is_empty() {
            let _ = entry.delete_credential();
            return Ok(());
        }
        entry
            .set_password(value.trim())
            .map_err(|e| CoreError::SecretStore(e.to_string()))
    }

    fn delete_secret(&self, name: &str) -> Result<()> {
        let entry = keyring::Entry::new(SERVICE_NAME, name)
            .map_err(|e| CoreError::SecretStore(e.to_string()))?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(CoreError::SecretStore(e.to_string())),
        }
    }
}

/// Backend em memória para testes unitários.
#[derive(Default)]
pub struct MemorySecretBackend {
    map: Mutex<HashMap<String, String>>,
}

impl SecretBackend for MemorySecretBackend {
    fn get_secret(&self, name: &str) -> Result<Option<String>> {
        Ok(self.map.lock().unwrap().get(name).cloned())
    }

    fn set_secret(&self, name: &str, value: &str) -> Result<()> {
        let mut guard = self.map.lock().unwrap();
        if value.trim().is_empty() {
            guard.remove(name);
        } else {
            guard.insert(name.to_string(), value.trim().to_string());
        }
        Ok(())
    }

    fn delete_secret(&self, name: &str) -> Result<()> {
        self.map.lock().unwrap().remove(name);
        Ok(())
    }
}

/// Fachada de alto nível para leitura/gravação de chaves no cofre nativo.
pub struct SecretStore {
    backend: Box<dyn SecretBackend>,
}

impl Default for SecretStore {
    fn default() -> Self {
        Self::native()
    }
}

impl SecretStore {
    pub fn native() -> Self {
        Self {
            backend: Box::new(KeyringBackend),
        }
    }

    pub fn in_memory() -> Self {
        Self {
            backend: Box::new(MemorySecretBackend::default()),
        }
    }

    pub fn get(&self, name: &str) -> Result<Option<String>> {
        self.backend.get_secret(name)
    }

    pub fn set(&self, name: &str, value: &str) -> Result<()> {
        self.backend.set_secret(name, value)
    }

    pub fn delete(&self, name: &str) -> Result<()> {
        self.backend.delete_secret(name)
    }

    pub fn has_key(&self, name: &str) -> bool {
        self.get(name).ok().flatten().is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cofre_em_memoria_salva_le_e_remove() {
        let store = SecretStore::in_memory();
        assert!(!store.has_key(KEY_GOOGLE_AI_STUDIO));
        store
            .set(KEY_GOOGLE_AI_STUDIO, "  chave-de-teste  ")
            .unwrap();
        assert_eq!(
            store.get(KEY_GOOGLE_AI_STUDIO).unwrap().as_deref(),
            Some("chave-de-teste")
        );
        assert!(store.has_key(KEY_GOOGLE_AI_STUDIO));
        store.delete(KEY_GOOGLE_AI_STUDIO).unwrap();
        assert!(!store.has_key(KEY_GOOGLE_AI_STUDIO));
    }
}
