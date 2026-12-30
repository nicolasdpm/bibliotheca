//! Guarda automatizada de higiene para o repositório público **Bibliotheca**.
//! Garante que nenhum caminho local absoluto, credencial acidental ou formato
//! fora do escopo PDF entre no código versionado.

use regex::Regex;
use std::path::Path;
use walkdir::WalkDir;

const FORBIDDEN_LITERALS: &[&str] = &[
    "C:\\Users\\",
    "D:\\",
    "/Users/",
    "/home/",
    "AIzaSy",
    "sk-ant-",
    "gho_",
    "ghp_",
    "github_pat_",
    "output=epub",
    "download=epub",
];

#[test]
fn repositorio_publico_sem_vazamentos() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let repo_root = manifest_dir
        .parent()
        .and_then(Path::parent)
        .expect("raiz do workspace não encontrada");

    let out_of_scope_re = Regex::new(r"(?i)\bepub\b").expect("regex válida");

    let mut violations = Vec::new();
    for entry in WalkDir::new(repo_root).into_iter().filter_entry(|e| {
        let name = e.file_name().to_string_lossy();
        name != "target" && name != ".git"
    }) {
        let Ok(entry) = entry else { continue };
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        let file_name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
        if file_name == "leak_guard.rs" || file_name == "Cargo.lock" {
            continue;
        }
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if !matches!(
            ext.as_str(),
            "rs" | "toml" | "md" | "yml" | "yaml" | "json" | "txt" | ""
        ) {
            continue;
        }
        let Ok(content) = std::fs::read_to_string(path) else {
            continue;
        };
        for literal in FORBIDDEN_LITERALS {
            if content.contains(literal) {
                violations.push(format!(
                    "{}: contém padrão proibido '{}'",
                    path.display(),
                    literal
                ));
            }
        }
        if out_of_scope_re.is_match(&content) {
            violations.push(format!(
                "{}: contém menção fora do escopo PDF",
                path.display()
            ));
        }
    }

    assert!(
        violations.is_empty(),
        "Problemas de higiene detectados no repositório público:\n{}",
        violations.join("\n")
    );
}
