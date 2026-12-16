---
name: pdf-design
description: Padrões para gerar PDFs profissionais (relatórios, propostas, currículos, apostilas, contratos) com create_pdf - capa, hierarquia, tabelas, KPIs, gráficos, callouts e paletas. Use antes de criar qualquer PDF.
---

# PDFs com design

Como montar (create_pdf com `markdown`)
- `cover: true` para relatórios e propostas (título, subtítulo, autor, data); sem capa para documentos curtos.
- Abra com um resumo de 2-4 frases e, se houver números, cartões de KPI:
  `<div class="kpis"><div class="kpi"><div class="v">R$ 1,2M</div><div class="l">Receita</div></div>...</div>`
- `##` para seções (linha de destaque automática), `###` para subseções. Parágrafos curtos.
- Tabelas Markdown viram tabelas temáticas (cabeçalho colorido, zebra). Alinhe números à direita com `---:`.
- Gráficos: bloco ```chart com JSON:
  - barras: `{"type":"bar","title":"...","labels":[...],"values":[...]}`
  - linhas com séries: `{"type":"line","labels":[...],"series":[{"name":"2025","values":[...]},{"name":"2026","values":[...]}]}`
  - pizza/rosca: `{"type":"pie"|"donut","labels":[...],"values":[...]}`
- Callouts: `> **Nota:** ...`, `> **Atenção:** ...`, `> **Dica:** ...`
- Diagramas: gere um .svg com create_diagram e inclua com `![legenda](caminho.svg)`.

Paletas: oceano, corporativo, esmeralda, grafite, terra, violeta, mono (impressão em preto e branco).
`landscape: true` para tabelas largas. Para layout totalmente livre, passe `html` completo com seu próprio CSS.

Qualidade
- Uma ideia por seção; títulos que dizem a conclusão ("Margem caiu 4 p.p. no Sul") em vez de rótulos ("Margem").
- Números com unidade e período. Fontes citadas no fim.
- Revise o PDF: se houver modelo de visão, converta a 1ª página em imagem e use vision para checar o visual.
