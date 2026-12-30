---
version: alpha
name: Bibliotheca Graphite & Paper
description: Sistema visual sóbrio para pesquisa bibliográfica filosófica em Rust puro (egui). Tema Dark Grafite inspirado em Zed e tema Light Papel Editorial.
colors:
  bg-base: "#14161B"
  bg-panel: "#1A1D24"
  bg-surface: "#222630"
  bg-hover: "#2A2F3C"
  border-hairline: "#2C313D"
  border-strong: "#3A4152"
  text-primary: "#E6E8EE"
  text-secondary: "#9AA3B5"
  text-muted: "#697285"
  accent-primary: "#C89B54"
  accent-primary-hover: "#D7AC68"
  accent-link: "#5A86C8"
  status-ok: "#4FA87B"
  status-warn: "#D49B4B"
  status-err: "#D15B5B"
  light-bg-base: "#F5F3EE"
  light-bg-panel: "#ECE8DF"
  light-bg-surface: "#FFFFFF"
  light-bg-hover: "#E2DDD2"
  light-border-hairline: "#D8D2C5"
  light-text-primary: "#1D2026"
  light-text-secondary: "#555C68"
  light-text-muted: "#7A8291"
  light-accent-primary: "#9B6E2B"
typography:
  display:
    fontFamily: "Inter, Segoe UI, sans-serif"
    fontSize: 20px
    fontWeight: 600
    lineHeight: 1.25
    letterSpacing: -0.01em
  heading:
    fontFamily: "Inter, Segoe UI, sans-serif"
    fontSize: 15px
    fontWeight: 600
    lineHeight: 1.3
  body:
    fontFamily: "Inter, Segoe UI, sans-serif"
    fontSize: 13px
    fontWeight: 400
    lineHeight: 1.45
  label:
    fontFamily: "Inter, Segoe UI, sans-serif"
    fontSize: 12px
    fontWeight: 500
    lineHeight: 1.3
  mono:
    fontFamily: "JetBrains Mono, Cascadia Mono, Consolas, monospace"
    fontSize: 12px
    fontWeight: 400
    lineHeight: 1.4
spacing:
  xs: 4px
  sm: 8px
  md: 12px
  lg: 16px
  xl: 24px
rounded:
  sm: 4px
  md: 6px
  full: 9999px
components:
  button-primary:
    backgroundColor: "{colors.accent-primary}"
    textColor: "#14161B"
    rounded: "{rounded.sm}"
    padding: 8px
  button-secondary:
    backgroundColor: "{colors.bg-surface}"
    textColor: "{colors.text-primary}"
    rounded: "{rounded.sm}"
    padding: 8px
  input:
    backgroundColor: "{colors.bg-base}"
    textColor: "{colors.text-primary}"
    rounded: "{rounded.sm}"
    padding: 8px
  card:
    backgroundColor: "{colors.bg-panel}"
    rounded: "{rounded.md}"
    padding: 12px
---

# Bibliotheca — Especificação Visual

## Overview
A interface do **Bibliotheca** privilegia silêncio visual, densidade informacional acadêmica e velocidade de resposta — próxima de ferramentas profissionais de engenharia em Rust (**Zed**, **RustyFiles**, **Rerun**) e catálogos bibliográficos sérios. Não há neon, não há gradientes decorativos, não há animações desnecessárias.

## Colors
- **Dark Grafite (padrão):** superfícies neutras frias (`#14161B` → `#1A1D24` → `#222630`) com bordas finas `1px` (`#2C313D`).
- **Acento primário único:** Âmbar Pergaminho (`#C89B54`), reservado para ações primárias, aba selecionada e destaque de aprovação.
- **Acento técnico:** Azul Ardósia (`#5A86C8`), usado em links, foco de campos e badges informativos.
- **Light Papel (alternável):** superfícies quentes discretas (`#F5F3EE` → `#ECE8DF` → `#FFFFFF`) pensadas para leitura prolongada de folhas de rosto em PDF.

## Typography
- Interface limpa em sans-serif (`13px` corpo, `12px` rótulos e chips, `15px` cabeçalhos de painel).
- Dados estruturais (códigos de volume `T01_V02`, datas, contagens de páginas, SHA-256, logs de ferramenta do agente) sempre em fonte monoespaçada (`12px`).

## Layout
Arquitetura de **3 painéis redimensionáveis + barra de status de `24px`**:
1. **Sidebar esquerda (`216px`):** navegação principal (Busca · Agente IA · Biblioteca · Downloads · Lacunas · Configurações).
2. **Área central flexível:** tabela densa de resultados com chips de expansão onomástica, ou console do Agente IA com timeline de ferramentas, ou assistente de organização Dry-Run.
3. **Inspetor + Visualizador PDF à direita (`380px`–`560px`):** preview nativo renderizado em Rust puro (`hayro`), atalho para folhas de rosto (págs. 1–15), auditoria forense e editor de metadados Info/XMP.

## Elevation & Depth
Design **plano** baseado em contraste tonal sutil e bordas hairline de `1px`. Sem sombras borradas nem *glassmorphism*.

## Shapes
Cantos contidos: `4px` em botões, inputs e badges; `6px` em cartões e painéis de aprovação; `9999px` apenas em chips de filtro e indicadores de status.

## Components
- **Chips de Expansão Onomástica:** exibem variações latinas/vernáculas clicáveis acima da tabela de resultados; podem ser ativadas ou desativadas individualmente antes da busca.
- **Tabela de Resultados:** linhas compactas (`28px`–`32px`), zebrado sutil, coluna monoespaçada para ano/volume/páginas, badge claro para modo de download (`Direto` / `Assistido` / `Referência`).
- **Cartão de Aprovação (Agente IA):** borda esquerda de `3px` em Âmbar Pergaminho listando exatamente os arquivos afetados antes de qualquer ação de escrita em disco, com botões `Aprovar e Executar` e `Recusar`.

## Do's and Don'ts
- **Faça:** mantenha contraste alto, alinhamento tabular, hierarquia clara e estados vazios instrutivos em Português BR.
- **Não faça:** usar neon, roxo/ciano saturado, gradientes de fundo, bordas grossas (`> 1px` exceto barra lateral de `3px` em alertas/aprovações) ou textos promocionais.
