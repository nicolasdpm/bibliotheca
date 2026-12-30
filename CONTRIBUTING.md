# Como contribuir

Toda ajuda é bem-vinda, programando ou não.

## Para estudantes e pesquisadores de filosofia

Você não precisa saber programar para ajudar:

- **Achou um erro ou travamento?** Abra uma [Issue de bug](https://github.com/nicolasdpm/bibliotheca/issues/new?template=bug_report.md).
- **Faltou um autor ou variação de nome?** Abra uma [sugestão de autor](https://github.com/nicolasdpm/bibliotheca/issues/new?template=sugestao_autor.md) com o nome canônico, variações (latim, grego, outros idiomas) e obras principais.
- **Ideias, dúvidas ou opinião geral?** Passe na aba [Discussions](https://github.com/nicolasdpm/bibliotheca/discussions).

## Para quem programa

Pull Requests são livres para revisão e avaliação.

1. Faça um fork e crie uma branch a partir da `main`.
2. Faça sua mudança (por exemplo: novos autores em `crates/bibliotheca-core/data/onomastics.toml`, correções de parser, melhorias na GUI/CLI ou novas fontes de PDF).
3. Antes de abrir o PR, rode:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

4. Abra o Pull Request explicando de forma simples o que mudou e como testou.

## Escopo do projeto

O Bibliotheca foca em **PDFs** de domínio público e acervos acadêmicos abertos. Respeite os termos e limites de uso de cada acervo — não inclua código para burlar CAPTCHAs ou controles de acesso.

Ao contribuir, seu código passa a ser distribuído sob a mesma licença do projeto (**GPL-3.0-only**).
