# Changelog

Todas as mudanças relevantes do **Bibliotheca** são registradas aqui. O projeto segue [versionamento semântico](https://semver.org/lang/pt-BR/).

## [Não lançado — pronto para v0.2.0-beta.1]

### Adicionado
- Catálogo onomástico expandido de 251 para **546 autores** (incluindo sofistas, socráticos menores, comentaristas gregos de Aristóteles, patrística oriental e ocidental, escolástica medieval, segunda escolástica, falsafa, filosofia judaica, renascimento, filosofia moderna, analítica, russa e luso-brasileira) e taxonomia correspondente.
- Inteligência onomástica sem IA: normalização fonética/latina (`æ`/`œ`/`ph`/`th`/`y`), remoção de honoríficos, tolerância a erro de digitação (Levenshtein `<= 1`), busca reversa por obra conhecida e consultas internacionais separadas (`international_queries`).
- 5 novas bibliotecas digitais abertas de PDF (**14 fontes totais**): **e-rara (Suíça)**, **HAL**, **OpenAlex**, **Zenodo** e **Wikisource** (`la`/`pt`/`fr`/`en` com cadência anti-429 e interleaving).
- Ranqueamento inteligente sem IA (`search_all_smart` + `compute_relevance_score`) com avaliação por autor individual, penalidade de homônimos/coletâneas gigantes, filtro de ruído, mapa ISO 639-1/2 e deduplicação cruzada (IA + Open Library + MDZ + artigos).
- Nova ferramenta do agente `listar_pdfs_biblioteca`, flags CLI `--modelo`, `--visao`, `--max-etapas`, `--json-trace` e comando `config definir-modelo` (além de leitura de chave via stdin em `config definir-chave`).

### Corrigido e Endurecido
- Modelo padrão do Google AI Studio atualizado de `gemini-2.5-flash` (descontinuado para novas chaves) para **`gemini-3.5-flash-lite`**.
- Segurança: chave Gemini enviada via header `x-goog-api-key` (nunca na URL); erros HTTP sanitizados via `without_url()` nos provedores LLM e nos conectores de acervos; `SandboxGuard` bloqueando symlinks (inclusive dangling), drive-relative e ADS no Windows; política SSRF e extensão `.pdf` obrigatória aplicada na CLI `baixar`, GUI e agente.
- Protocolo Gemini: agrupamento de múltiplas `functionResponse` e imagens de visão no mesmo turno `user`, coerção de objetos JSON, preservação de `thoughtSignature`, filtro de `thought: true`, retry com `retryDelay` em HTTP 429/503 e retorno explícito `AgentRunOutcome::Error`.
- `mdz.rs` migrado para digitalizados da BSB no Internet Archive; `gallica.rs` com fallback gracioso em 403/429 e `tag_stack` + regex ARK; `google_books.rs` com mensagem clara em 429 sem chave; filtro anti-*borrow-only* (HTTP 401/403) em IA/OL/MDZ e `public_domain` checado por ano.
- `downloader.rs`: validação `%PDF-` + `audit_pdf` antes de substituir arquivo existente, trava por destino, recuperação de HTTP `416`, timeout dedicado de 18s para `ws-export` e emissão garantida de `DownloadEvent::Erro`.
- GUI: corrigido overflow horizontal que empurrava botões (`Baixar PDF`, `Abrir página`, `Abrir no Inspetor`, `Cancelar`, `p · w/p`) para fora da janela; textos longos truncam com tooltip completo; Inspetor inicia recolhido, abre ao clicar em qualquer resultado e exibe todos os metadados/links/botão `Baixar PDF` com wrap; `ScrollArea` adicionada em Lacunas; campos de Configurações/Metadados/Agente/Barra de status travados na largura disponível; fonte do sistema carregada como fallback Unicode (elimina quadrados `□` em macrons/grego/setas); eliminados clones por frame.
- GUI: `BatchDownloader` compartilhado, `resolve_agent_approval` preservando chaves e sem travar `agent_running`, `disabled_variants` aplicado a `international_queries` e feedback real de erros do cofre/config.
- `organizer.rs`: remoção recursiva de diretórios vazios ao desfazer lotes e `Gap Report` agrupando corretamente por autor + obra.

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
