//! Sandbox estrita de caminhos para o Agente IA (bloqueia traversal e acesso fora da biblioteca).

use std::path::{Component, Path, PathBuf};

use thiserror::Error;

#[derive(Debug, Error)]
pub enum SandboxError {
    #[error("Acesso negado pela sandbox: o caminho '{0}' está fora da pasta da biblioteca.")]
    OutsideLibrary(String),

    #[error("Caminho inválido na sandbox: '{0}'")]
    InvalidPath(String),
}

/// Guarda de segurança garantindo que o agente opere apenas dentro de `library_root`.
#[derive(Debug, Clone)]
pub struct SandboxGuard {
    root: PathBuf,
}

impl SandboxGuard {
    pub fn new(library_root: &Path) -> std::io::Result<Self> {
        let canonical = if library_root.exists() {
            library_root.canonicalize()?
        } else {
            std::fs::create_dir_all(library_root)?;
            library_root.canonicalize()?
        };
        Ok(Self { root: canonical })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Resolve um caminho relativo ou absoluto e garante que ele pertence à raiz da biblioteca.
    pub fn resolve_inside(&self, requested: &str) -> Result<PathBuf, SandboxError> {
        let trimmed = requested.trim();
        if trimmed.is_empty() {
            return Err(SandboxError::InvalidPath("caminho vazio".into()));
        }
        let req = Path::new(trimmed);
        // Rejeita explicitamente segmentos '..' em caminhos relativos
        if req.components().any(|c| matches!(c, Component::ParentDir)) {
            return Err(SandboxError::OutsideLibrary(trimmed.to_string()));
        }

        let candidate = if req.is_absolute() {
            req.to_path_buf()
        } else {
            self.root.join(req)
        };

        // Canonicaliza se existir; se não existir, canonicaliza o pai existente e valida prefixo.
        let resolved = if candidate.exists() {
            candidate
                .canonicalize()
                .map_err(|e| SandboxError::InvalidPath(e.to_string()))?
        } else {
            let mut ancestor = candidate.as_path();
            let mut suffix = Vec::new();
            while !ancestor.exists() {
                if let Some(name) = ancestor.file_name() {
                    suffix.push(name.to_os_string());
                } else {
                    break;
                }
                match ancestor.parent() {
                    Some(p) => ancestor = p,
                    None => break,
                }
            }
            let mut base = ancestor
                .canonicalize()
                .map_err(|e| SandboxError::InvalidPath(e.to_string()))?;
            for seg in suffix.into_iter().rev() {
                base.push(seg);
            }
            base
        };

        if !resolved.starts_with(&self.root) {
            return Err(SandboxError::OutsideLibrary(trimmed.to_string()));
        }
        Ok(resolved)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn bloqueia_traversal_e_caminhos_externos() {
        let dir = tempdir().unwrap();
        let outside = tempdir().unwrap();
        let guard = SandboxGuard::new(dir.path()).unwrap();

        assert!(guard.resolve_inside("Tomismo/Caetano.pdf").is_ok());
        assert!(guard.resolve_inside("../fora.pdf").is_err());
        assert!(guard.resolve_inside("Tomismo/../../fora.pdf").is_err());
        assert!(guard
            .resolve_inside(&outside.path().join("secreto.pdf").to_string_lossy())
            .is_err());
    }
}
