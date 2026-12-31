//! Sandbox estrita de caminhos para o Agente IA.
//! Bloqueia traversal (`..`), caminhos externos, symlinks (inclusive quebrados/dangling),
//! caminhos drive-relative (`C:foo.pdf`), Alternate Data Streams (`foo:stream`) e nomes
//! reservados do Windows.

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

fn is_windows_reserved_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).to_ascii_uppercase();
    matches!(
        stem.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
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

    /// Resolve um caminho relativo ou absoluto e garante que ele pertence à raiz da biblioteca,
    /// sem atravessar symlinks nem usar truques de caminhos do Windows.
    pub fn resolve_inside(&self, requested: &str) -> Result<PathBuf, SandboxError> {
        let trimmed = requested.trim();
        if trimmed.is_empty() || trimmed.contains('\0') {
            return Err(SandboxError::InvalidPath(
                "caminho vazio ou inválido".into(),
            ));
        }

        let req = Path::new(trimmed);
        let mut saw_prefix = false;
        let mut saw_root = false;

        for comp in req.components() {
            match comp {
                Component::ParentDir => {
                    return Err(SandboxError::OutsideLibrary(trimmed.to_string()));
                }
                Component::Prefix(_) => {
                    saw_prefix = true;
                }
                Component::RootDir => {
                    saw_root = true;
                }
                Component::Normal(os_name) => {
                    let s = os_name.to_string_lossy();
                    // Rejeita Alternate Data Streams (ex.: "arquivo.pdf:stream") e nomes reservados Windows.
                    if s.contains(':') {
                        return Err(SandboxError::InvalidPath(format!(
                            "stream/caractere proibido em '{s}'"
                        )));
                    }
                    if s.ends_with('.') || s.ends_with(' ') || is_windows_reserved_name(&s) {
                        return Err(SandboxError::InvalidPath(format!(
                            "nome reservado ou inválido: '{s}'"
                        )));
                    }
                }
                Component::CurDir => {}
            }
        }

        // No Windows, `C:foo.pdf` tem Prefix sem RootDir (drive-relative) e NÃO deve ser unido à raiz.
        if saw_prefix && !saw_root {
            return Err(SandboxError::OutsideLibrary(trimmed.to_string()));
        }

        let candidate = if req.is_absolute() {
            req.to_path_buf()
        } else {
            self.root.join(req)
        };

        // Percorre os ancestrais usando `symlink_metadata` (não segue links quebrados/dangling).
        let mut probe = candidate.clone();
        let mut suffix = Vec::new();
        loop {
            match std::fs::symlink_metadata(&probe) {
                Ok(meta) => {
                    if meta.file_type().is_symlink() {
                        return Err(SandboxError::OutsideLibrary(format!(
                            "symlink não permitido na sandbox: '{trimmed}'"
                        )));
                    }
                    break;
                }
                Err(_) => {
                    if let Some(name) = probe.file_name() {
                        suffix.push(name.to_os_string());
                    } else {
                        break;
                    }
                    if !probe.pop() {
                        break;
                    }
                }
            }
        }

        let mut resolved = probe
            .canonicalize()
            .map_err(|e| SandboxError::InvalidPath(e.to_string()))?;

        // Verifica também que nenhum componente dentro do trecho existente entre root e probe é symlink.
        if let Ok(rel) = resolved.strip_prefix(&self.root) {
            let mut cur = self.root.clone();
            for part in rel.components() {
                cur.push(part);
                if let Ok(m) = std::fs::symlink_metadata(&cur) {
                    if m.file_type().is_symlink() {
                        return Err(SandboxError::OutsideLibrary(format!(
                            "symlink não permitido na sandbox: '{trimmed}'"
                        )));
                    }
                }
            }
        }

        for seg in suffix.into_iter().rev() {
            resolved.push(seg);
        }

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
        assert!(guard.resolve_inside("arquivo.pdf:ads_stream").is_err());
        assert!(guard.resolve_inside("CON.pdf").is_err());
        assert!(guard.resolve_inside("NUL").is_err());
        #[cfg(windows)]
        assert!(guard.resolve_inside("C:evil.pdf").is_err());
        assert!(guard
            .resolve_inside(&outside.path().join("secreto.pdf").to_string_lossy())
            .is_err());
    }
}
