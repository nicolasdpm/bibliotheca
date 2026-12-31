# Bibliotheca

Ferramenta em **Rust puro** para buscar, inspecionar e organizar **PDFs de filosofia e história das ideias** em domínio público e acervos abertos. Tem interface gráfica (`bibliotheca-gui`) e linha de comando (`bibliotheca`).

Funciona **100% sem IA**. Se você quiser usar um agente opcional para ajudar nas buscas e na conferência de folhas de rosto, basta configurar sua própria chave de API.

> **Versão atual:** `v0.2.0-beta.1` (pre-release). Já dá para usar no dia a dia, e vamos continuar expandindo ainda mais o catálogo de autores, os acervos integrados e a interface nas próximas versões.

---

## Como ajudar

- **Estudantes e pesquisadores de filosofia:** usem o programa e contem o que acharam. Se algum autor faltar, se uma busca vier ruim ou se algo estiver confuso, abram uma [**Issue**](https://github.com/nicolasdpm/bibliotheca/issues) ou passem na aba [**Discussions**](https://github.com/nicolasdpm/bibliotheca/discussions).
- **Quem programa:** Pull Requests são livres e bem-vindos para revisão e avaliação — desde correções pequenas e novos autores em `crates/bibliotheca-core/data/onomastics.toml` até melhorias na interface, no parser de volumes ou em novas fontes de PDF. Veja [`CONTRIBUTING.md`](CONTRIBUTING.md).

---

## Como começar

### Windows (sem instalar Rust)

1. Baixe o `.zip` em [**Releases**](https://github.com/nicolasdpm/bibliotheca/releases).
2. Extraia a pasta.
3. Abra `bibliotheca-gui.exe` (ou use `bibliotheca.exe` no terminal).

### Compilando do código-fonte

Precisa do Rust stable (`1.82+`).

```bash
git clone https://github.com/nicolasdpm/bibliotheca.git
cd bibliotheca
cargo build --release --workspace
cargo run --release -p bibliotheca-gui
```

---

## Tutorial rápido — Sem IA (padrão)

### Pela interface gráfica

1. Abra a aba **Busca** e digite o nome do autor (ex.: `Caetano`, `Ficino`, `Proclo`).
2. O programa expande as variações sozinho (latim, grego, vernáculo, genitivos). Marque ou desmarque as que quiser.
3. Clique em **Buscar** e baixe os PDFs disponíveis.
4. Na aba **Biblioteca**, abra qualquer PDF para ver a folha de rosto, editar metadados ou clicar em **Organizar** (com pré-visualização antes de mover e botão **Desfazer**).

### Pelo terminal (CLI)

```bash
# Ver variações de um autor
bibliotheca expandir "Caetano"

# Buscar PDFs em acervos abertos
bibliotheca buscar "Cajetanus" --limite 20

# Auditar um PDF local (páginas, palavras/pág., SHA-256 e metadados)
bibliotheca inspecionar livro.pdf

# Pré-visualizar organização e renomeação (não move nada)
bibliotheca organizar ./meus_pdfs

# Aplicar a organização (registra lote para desfazer depois)
bibliotheca organizar ./meus_pdfs --aplicar

# Desfazer o último lote
bibliotheca desfazer

# Ver tomos faltantes em coleções multivolume
bibliotheca lacunas ./meus_pdfs

# Exportar catálogo em BibTeX (ou ris, csv, md)
bibliotheca exportar ./meus_pdfs --formato bibtex --saida catalogo.bib
```

---

## Tutorial rápido — IA opcional (sua própria chave)

As chaves ficam salvas no cofre do sistema operacional (Credential Manager / Keychain / Secret Service), nunca em texto puro.

### Google AI Studio (Gemini)

Para obter a chave API do Google AI Studio, vá em https://aistudio.google.com/apikey, faça login, clique em **Create API key** e copie a chave. Depois cole na aba **Configurações** ou rode:

```bash
bibliotheca config definir-chave gemini SUA_CHAVE_AQUI
```

### OpenAI / OpenRouter / DeepSeek / Groq / Ollama local

Pegue sua chave no painel do provedor (para Ollama local, use a URL `http://localhost:11434/v1` na aba **Configurações**). Para salvar a chave:

```bash
bibliotheca config definir-chave openai SUA_CHAVE_AQUI
```

### Anthropic (Claude)

Gere a chave em https://console.anthropic.com/settings/keys e salve com:

```bash
bibliotheca config definir-chave anthropic SUA_CHAVE_AQUI
```

### Chaves opcionais de acervos

- **Google Books:** crie uma chave no Google Cloud Console (Books API) e rode `bibliotheca config definir-chave gbooks SUA_CHAVE`.
- **Europeana:** registre em https://pro.europeana.eu/page/get-api e rode `bibliotheca config definir-chave europeana SUA_CHAVE`.
- **DPLA:** solicite em https://pro.dp.la/developers/api-codex e rode `bibliotheca config definir-chave dpla SUA_CHAVE`.

### Usando o agente pela CLI

```bash
bibliotheca agente "Busque comentários de Caetano sobre a Suma e liste os tomos faltantes" --pasta ./meus_pdfs
```

O agente roda em sandbox restrita à pasta da biblioteca, sem shell e sem permissão para apagar arquivos. Ações que escrevem no disco pedem confirmação.

---

## Adicionando seus próprios autores

Você pode acrescentar autores sem recompilar o programa criando `%APPDATA%\Bibliotheca\onomastics_custom.toml` (Windows) ou `~/.config/Bibliotheca/onomastics_custom.toml` (Linux):

```toml
[[authors]]
canonical = "Francisco Zumel"
tradition = "Segunda Escolástica"
folder = "Tomismo/Zumel"
variants = ["Franciscus Zumel", "Zumel", "Francisco Zumel"]
works = ["De Deo Uno", "Variarum Disputationum"]
```

---

## O que já existe nesta versão

- Catálogo onomástico com **546 autores** (PT/LA/EL/DE/FR/EN/IT/ES, genitivos latinos, normalização fonética `æ`/`œ`/`ph`/`th`, tolerância a erro de digitação e busca reversa por título de obra).
- Busca paralela inteligente de **PDFs** em **14 fontes**: Internet Archive, Gallica (BnF), MDZ (BSB via IA), e-rara (Suíça), Google Books (assistido), Open Library, PRDL, HathiTrust, HAL, OpenAlex, Zenodo, Wikisource (`la`/`pt`/`fr`/`en`), Europeana e DPLA.
- Ranqueamento por relevância acadêmica, filtro automático de livros *borrow-only* (evita 401/403), deduplicação entre fontes e checagem de domínio público por ano.
- Fila de downloads com retomada HTTP `Range`, recuperação de HTTP `416`, trava por destino e validação `%PDF-` + integridade antes de substituir arquivos existentes.
- Visualizador PDF embutido (`hayro`) em Rust puro, com atalhos para folhas de rosto (págs. 1–15) e cálculo de palavras/página.
- Reconhecimento de algarismos romanos, `Tomus` / `Volumen` / `Pars` / `Liber` e relatório de lacunas agrupado por obra.
- Renomeação e organização com *Dry-Run* e *Undo* (removendo pastas vazias criadas no lote).
- Exportação em BibTeX, RIS, CSV e Markdown.
- Agente IA opcional (`gemini-3.5-flash-lite`, OpenAI-compatível e Anthropic) em sandbox reforçada (sem shell, sem exclusão, bloqueio de symlinks/SSRF, chave via header `x-goog-api-key`) e visão opt-in de página.

---

## Próximos passos

- Continuar expandindo o catálogo de autores (mais comentaristas escolásticos, autores orientais e filosofia latino-americana).
- Adicionar mais bibliotecas digitais abertas de PDFs (Biblioteca Digital Hispánica, Biblioteca Nacional Digital, Persée, Digizeitschriften).
- Publicar binários prontos também para Linux e macOS.
- Melhorar ainda mais a identificação de homônimos em acervos modernos e a leitura de folhas de rosto.
- Ajustar interface e fluxos com base no retorno de quem usar.

---

## Agradecimentos

Obrigado a todos os estudantes, leitores e desenvolvedores que testarem o programa, reportarem problemas, participarem das discussões ou mandarem Pull Requests.

Um agradecimento especial ao **José César**, amigo que me fez pensar que essa seria uma boa ideia para quem quer buscar e organizar obras de filosofia com mais facilidade.

---

## Licença

Distribuído sob a **GNU General Public License v3.0 (GPL-3.0-only)**. Veja [`LICENSE`](LICENSE).
