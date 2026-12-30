# Changelog

Todas as mudanças relevantes do **Bibliotheca** são registradas aqui. O projeto segue [versionamento semântico](https://semver.org/lang/pt-BR/).

## [0.1.0-beta.1] - 2026-12-30

Primeira pre-release pública.

### Incluído
- Workspace em Rust puro com 5 crates: `bibliotheca-core`, `bibliotheca-sources`, `bibliotheca-agent`, `bibliotheca-cli` e `bibliotheca-gui`.
- Catálogo onomástico inicial com **251 autores** e variações em PT/LA/EL/DE/FR/EN/IT/ES (incluindo genitivos latinos), extensível via `onomastics_custom.toml`.
- Busca paralela de PDFs em Internet Archive, Gallica (BnF), MDZ (BSB), Google Books (assistido), Open Library, PRDL, HathiTrust e Europeana/DPLA (BYOK).
- Fila de downloads com retomada HTTP `Range` (`.part`) e auditoria automática de integridade pós-download.
- Visualizador e inspetor forense de PDFs em Rust puro (`hayro` + `lopdf`) com SHA-256, palavras/página e edição atômica de metadados Info.
- Parser de algarismos romanos e divisões (`Tomus`/`Volumen`/`Pars`/`Liber`) com relatório de lacunas.
- Organizador/renomeador com *Dry-Run*, proteção contra sobrescrita e *Undo* de lotes.
- Catálogo local ACID em `redb` e exportação para BibTeX, RIS, CSV e Markdown.
- Agente IA opcional (Gemini, OpenAI-compatível e Anthropic) em sandbox segura (sem shell e sem exclusão), com chaves salvas no cofre do sistema operacional e visão opt-in por página.
- Interface gráfica `eframe`/`egui` com temas Dark Grafite e Light Papel Editorial, e CLI completa em Português BR.
