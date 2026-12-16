---
name: apresentacoes-design
description: Processo e padrão de design para apresentações PowerPoint (.pptx) profissionais - roteiro, títulos-conclusão, tipos de slide, números com variação, leitura dos dados, paletas e revisão visual. Use SEMPRE antes de create_pptx.
---

# Apresentações profissionais com create_pptx

A ferramenta `create_pptx` já cuida de grade, alinhamento, fontes, paleta, ícones, gráficos nativos e formato brasileiro dos números, e avisa quando um texto não cabe. O seu trabalho é o **conteúdo e o roteiro**. Não escreva python-pptx nem matplotlib.

## 1. Planeje antes de gerar
Responda para si mesmo, em 3 linhas:
- **Para quem é?** Diretoria (pouco texto, números grandes) ou time técnico (mais detalhe, tabelas)?
- **Qual é a mensagem principal?** Uma frase. Ela vira o subtítulo da capa.
- **Qual é o roteiro?** Abertura (capa e agenda) → contexto (números gerais) → análise (um achado por slide) → o que fazer (planos e próximos passos).

Tamanho: reunião de 30 min = 8 a 12 slides. Divida em seções (`section`) quando passar de 10.

## 2. Regras que deixam o deck profissional
1. **Título = conclusão**, não assunto. ✗ "Desempenho por categoria" ✓ "Esporte lidera com 29% da receita". Pode ser uma pergunta: "Onde a conversão é forte e onde é fraca".
2. **Subtítulo = o que está sendo medido + período + base de comparação.** Ex.: "Sessões por canal, variação vs. mesmo período do ano anterior (01/07 a 15/07)".
3. **Todo número tem contexto**: `delta` (variação) e `compare` ("vs semana anterior"). Use `good: "down"` quando cair é bom (rejeição, custo, churn).
4. **Interprete os dados**: quase todo slide de dados leva `insight` ("O QUE ISSO DIZ" / "LEITURA") com 1 a 3 frases que citam os números: ==destaque== para o dado-chave, {+12%} e {-3%} para variações.
5. **Mostre a fonte**: `source` no slide ("GA4 via Looker Studio") e ressalvas em `footnote` ("os % são cálculos sobre o total, não campos nativos").
6. **Destaque só o que importa**: `highlight: true` em UM cartão de KPI; `highlight: ["Categoria"]` em UMA barra; `highlight_rows` numa linha da tabela.
7. **Tags acima do título** (`eyebrow`) dão o mapa da apresentação: "VISÃO GERAL", "CVR POR CANAL · WEB", "PLANOS DE AÇÃO".
8. **Pouco texto por bloco**: até ~25 palavras por cartão, até ~45 palavras na leitura. Se a ferramenta avisar que não coube, ENCURTE ou divida, não insista.
9. **Paleta pelo assunto ou pela marca do usuário**: `palette` ou `colors: {a, b, dark}` com as cores da marca. Uma cor dominante, uma de apoio; verde e vermelho só para variações.
10. **Fechamento acionável**: `plans` (hipótese, ação, embasamento, métrica) ou `closing` com 3 próximos passos concretos.

## 3. Qual tipo de slide usar
| Situação | Tipo |
|---|---|
| Abertura com objetivo e o que a análise faz | `cover` (com heading, items e flow) |
| Capa simples e escura | `cover` com `variant: "dark"` |
| Pauta com tempo | `agenda` (objective + columns com "5 min · Abertura") |
| Divisor de parte | `section` (kicker "SEÇÃO 02 · 20 MIN", pill) |
| 4 a 8 números do período | `kpis` (+ `text` ou `insight`) |
| Mesmas métricas em 2 a 4 recortes (Web+App, Web, App) | `groups` (+ `insights` lado a lado) |
| Um contraste forte (0,93% vs 0,69% → +36%) | `stat` |
| Comparar canais/itens com várias colunas | `table` (colunas `delta` coloridas, `comment` em itálico, `insight` embaixo) |
| Evolução, funil, composição | `chart` (+ `insight`, `metrics`, `axis_note`) |
| Testes e ações do próximo ciclo | `plans` |
| 4 frentes ou pilares de trabalho | `pillars` |
| Escopo, premissas, perfil | `iconlist` (+ `panel` com a frase-chave) |
| Processo em etapas | `flow` |
| Contexto ou "sobre este relatório" | `points` (intro + cartões numerados) |
| Antes x depois, prós x contras | `compare` |
| Encerramento | `closing` |

Gráfico: `bar` com `sort: "desc"` para ranking; `column` para poucas categorias ou duas séries; `line` para tempo; `doughnut` só com até 6 fatias; `stacked` para composição no tempo.

## 4. Exemplo (trecho)
```json
{"palette":"analytics","brand":{"name":"AI/R","tagline":"Agentic AI Engineering"},
 "footer":"AI/R | Webjump · Ciclo de CRO","period":"Semana 07/09–13/09 vs 31/08–06/09",
 "slides":[
  {"type":"kpis","eyebrow":"Visão geral","title":"Conversão geral cai com o Web; o App segura",
   "subtitle":"Semana analisada vs semana anterior","source":"GA4 · bloco Conversão Geral",
   "items":[{"label":"Sessões","value":1649076,"format":"integer","delta":0.102,"compare":"vs semana anterior"},
            {"label":"Conversão Web","value":0.0367,"format":"percent","dec":2,"delta":-0.203,"highlight":true},
            {"label":"Taxa de rejeição","value":0.2384,"format":"percent","delta":0.292,"good":"down"}],
   "insight":{"label":"O que isso diz","text":"A conversão caiu para **9,03%** {-3,7%}, puxada pelo Web {-20,3%}. O App subiu {+3,1%}."}},
  {"type":"table","eyebrow":"CVR por canal · Web","title":"Onde a conversão é forte e onde é fraca",
   "columns":[{"header":"Canal"},{"header":"Sessões","format":"integer","bold":true},{"header":"CVR","format":"percent"},{"header":"Variação","format":"delta"},{"header":"O que mostra","format":"comment"}],
   "rows":[["Orgânico",282898,0.0665,0.056,"converte melhor, mas encolheu"],["Mídias",301540,0.0273,-0.315,"volume sem qualidade"]],
   "insight":{"label":"Leitura","text":"O tráfego cresceu no lugar errado: Mídias {+29,0%} de sessões e CVR {-31,5%}."}}
 ]}
```

## 5. Revise antes de entregar
1. Leia os **AVISOS DE LAYOUT** da resposta do create_pptx e corrija todos.
2. Rode `preview_document` no arquivo. A prévia abre ao lado do chat para o usuário, e a revisão visual aponta problemas por slide.
3. Corrija e gere de novo (no máximo 2 rodadas). Confira se cada título bate com o número do slide.
4. Entregue com o caminho do arquivo e um resumo de 2 linhas do que tem.

Se o LibreOffice não estiver instalado, a revisão visual não roda: chame `install_dependency` com `name: "libreoffice"` (ele pergunta ao usuário).
