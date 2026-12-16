---
name: planilhas-design
description: Processo e padrão para planilhas Excel (.xlsx) profissionais - pequenas (controles, orçamentos) e bases longas (milhares de linhas) - com painel, resumos por fórmula, premissas, tabela do Excel, formatos brasileiros e revisão. Use SEMPRE antes de create_xlsx.
---

# Planilhas profissionais com create_xlsx

`create_xlsx` monta a planilha a partir de uma descrição em JSON e já aplica fonte, cores, formatos, tabela do Excel (filtro e faixas), totais, larguras, painéis congelados, impressão e a aba **Sobre**. Não escreva openpyxl.

## 1. Planeje antes de gerar
- **Quem usa e para quê?** Controle para preencher (precisa de entradas claras), relatório para ler (precisa de painel e resumo) ou base para analisar (precisa de tabela e filtros).
- **Quais abas?** Cada aba com um papel:
  | Aba | Tipo | Quando |
  |---|---|---|
  | Painel | `dashboard` | relatório para gestor: 4 a 8 números, leitura e 1 a 2 gráficos |
  | Resumo por X | `summary` | agrupar a base (por categoria, região, mês…) com fórmulas que recalculam |
  | Dados | `data` | a base, uma linha por registro (pedido, lançamento, cliente) |
  | Premissas | `inputs` | números que o usuário pode mudar (taxas, metas, câmbio) |
  | Sobre | automática | abas, legenda de cores, fonte, período e observações |
  Planilha pequena (até ~50 linhas, um assunto): uma aba `data` basta.

## 2. Regras que deixam a planilha profissional
1. **Fórmulas, nunca resultados fixos.** Total, diferença, %: tudo em fórmula. Em colunas calculadas use `formula` com nomes de coluna: `"={Quantidade}*{Preço unitário}"`.
2. **Entradas separadas das fórmulas.** Colunas que o usuário preenche: `"input": true` (azul com fundo amarelo). Fórmulas ficam em preto; ligações com outra aba, em verde.
3. **Premissas nomeadas.** Taxa, meta, câmbio vão na aba `inputs` com `name` (`imposto`, `meta_receita`) e são usadas pelo nome: `"={Receita bruta}*(1-imposto)"`. Nunca `*0.82` escondido na fórmula.
4. **Uma linha por registro, uma coluna por atributo.** Nada de células mescladas na base, nada de totais no meio dos dados, datas como data (`format: "date"`), percentuais como fração (0,18 → 18,0%).
5. **Formatos certos em todas as colunas:** `currency` (R$ com centavos), `currency0` (sem centavos, para totais grandes), `integer`, `decimal`, `percent`, `delta` (+5,2% / −3,1%), `date`, `month`, `text` (códigos, CEP, CPF: sempre texto).
6. **Listas de opções** em colunas de preenchimento (`options: ["Loja","App"]`) evitam erros de digitação.
7. **Resumos por fórmula**: `summary` com `by` e `values` gera SUMIFS/COUNTIFS que acompanham a base. Use `share_of` para "% do total" e `top` para os N maiores.
8. **Painel com conclusão no título** ("Suplementos e Dermocosméticos puxam a receita"), KPIs que a ferramenta transforma em fórmula sobre a base (`{"label":"Receita bruta","sheet":"Vendas","column":"Receita bruta","agg":"sum","format":"currency0"}`; `divide_by: "meta_receita"` para % da meta), `delta` com `compare`, e `insight` explicando o que os números dizem.
9. **Destaque com moderação**: `data_bar` só em tabelas curtas (em base longa ela cobre os números e é ignorada; use um ranking no painel), `color_scale` para desempenho, `delta` para variações, `highlight` para passar de um limite. Uma ou duas por aba.
10. **Documente**: `source`, `period`, `purpose` e `notes` vão para a aba Sobre e para o cabeçalho de cada aba.

## 3. Bases longas (milhares de linhas)
- Não coloque milhares de linhas no JSON da ferramenta: a resposta corta. Gere ou reaproveite um arquivo e passe em `rows_from`:
  - dados que já existem (CSV/JSON/XLSX do usuário): só aponte o caminho;
  - dados que você precisa criar ou limpar: escreva um script curto (Python com `csv`) que grave o CSV com `encoding="utf-8"`, rode, e passe o CSV.
- `columns` descreve formato, colunas de entrada e colunas calculadas; as demais vêm do cabeçalho do arquivo.
- A ferramenta cria a tabela do Excel, o total filtrável (SUBTOTAL), cabeçalho fixo e limita a impressão às primeiras 200 linhas (o arquivo tem tudo).
- Acima de ~300 mil linhas o Excel fica lento: resuma antes ou divida por ano.

## 4. Visões do painel
O painel é uma grade de 12 unidades. Primeiro uma linha de cartões de KPI, depois widgets que se encaixam em linhas (8+4, 6+6, 4+4+4, 12).
**Tema** (`theme`): `claro` (executivo, fundo cinza-claro e cartões brancos, bom para imprimir), `escuro` (preto com azul, estilo painel de uso/custos), `grafite` (cinza com âmbar), `navy` (azul-marinho com verde-água, estilo P&L executivo). Sem pedido do usuário, use `claro`.

| Pergunta do leitor | Visão | Como pedir |
|---|---|---|
| Quanto e comparado a quê? | cartões de KPI | `kpis` com `delta`, `compare`, `icon` (Lucide: circle-dollar-sign, wallet, shopping-cart, users, target…) e `spark` |
| Como evoluiu no tempo? | tendência | resumo com `period:"month"` + widget `chart` tipo `line` (largura 8) |
| O que mais pesa? | ranking | widget `ranking` sobre um resumo (`sheet`, `value`, `top`) |
| Como se divide? | composição | `chart` tipo `pie` (até 6 fatias; a legenda com % sai ao lado) |
| Onde as pessoas desistem? | funil | widget `funnel` com `steps` (mostra % sobre a etapa anterior) |
| Quem está acima ou abaixo? | comparação | `chart` tipo `column`/`bar` com `highlight:"first"` ou `"max"` |
| Quero ver os números | tabela | widget `table` sobre um resumo (com `growth:true` as variações saem com ▲/▼ coloridos) |
| E daí? | leitura | widget `insight` com 2 a 4 `items` e `tone` pos/neg/info |

Compatibilidade: para abrir em qualquer programa (prévias de arquivo, celular, visualizadores web), o IAM grava os valores calculados no arquivo, desenha embaixo de cada gráfico uma versão em células (barras que recalculam; aparece onde gráficos não são desenhados) e troca `area` por `line` e `doughnut` por `pie`, que todos desenham. Só use `"compat": false` no nível da planilha se o usuário pedir área ou rosca e for abrir no Excel.

Regras: 4 KPIs por linha (5 ou 6 viram 3 por linha); no máximo 6 widgets; cada widget responde uma pergunta; títulos curtos e o número que importa no título do painel. Gráficos, rankings, tabelas e minigráficos leem das abas de **resumo**, então crie os resumos antes (eles também são o lugar certo para conferir os números).

## 5. Exemplo
```json
{"path":"vendas_2026.xlsx","palette":"analytics","title":"Vendas 2026","source":"ERP · vendas.csv","period":"jan a nov/2026",
 "sheets":[
  {"type":"inputs","items":[{"label":"Imposto médio","name":"imposto","value":0.18,"format":"percent"}]},
  {"type":"data","name":"Vendas","rows_from":"vendas.csv","columns":[
     {"header":"Data","format":"date"},{"header":"Pedido","format":"text"},{"header":"Categoria"},{"header":"Quantidade","format":"integer"},
     {"header":"Preço unitário","format":"currency"},
     {"header":"Receita bruta","format":"currency","formula":"={Quantidade}*{Preço unitário}"},
     {"header":"Receita líquida","format":"currency","formula":"={Receita bruta}*(1-imposto)"}]},
  {"type":"summary","name":"Por categoria","from":"Vendas","by":"Categoria",
   "values":[{"column":"Receita bruta","agg":"sum","format":"currency0","label":"Receita bruta"},{"column":"Pedido","agg":"count","label":"Pedidos"}],
   "share_of":"Receita bruta","chart":{"type":"bar","title":"Receita por categoria"}},
  {"type":"summary","name":"Por mês","from":"Vendas","by":"Data","period":"month","growth":true,
   "values":[{"column":"Receita bruta","agg":"sum","format":"currency0","label":"Receita bruta"},{"column":"Pedido","agg":"count","label":"Pedidos"}]},
  {"type":"dashboard","theme":"claro","eyebrow":"Rede de farmácias · vendas","title":"Suplementos puxam a receita do ano",
   "kpis":[{"label":"Receita bruta","sheet":"Vendas","column":"Receita bruta","agg":"sum","format":"currency0","delta":0.12,"compare":"vs 2025","icon":"circle-dollar-sign","spark":{"sheet":"Por mês","column":"Receita bruta"}},
           {"label":"Pedidos","sheet":"Vendas","column":"Pedido","agg":"count","format":"integer","delta":-0.02,"compare":"vs 2025","icon":"shopping-cart","spark":{"sheet":"Por mês","column":"Pedidos","type":"column"}},
           {"label":"% da meta","sheet":"Vendas","column":"Receita bruta","agg":"sum","divide_by":"meta_receita","format":"percent","highlight":true,"icon":"target"}],
   "widgets":[
     {"type":"chart","title":"Receita por mês","span":8,"chart":{"sheet":"Por mês","type":"line","categories":"Data","values":["Receita bruta"]}},
     {"type":"ranking","title":"O que mais vendeu","sheet":"Por categoria","value":"Receita bruta","top":6,"span":4},
     {"type":"table","title":"Desempenho por mês","sheet":"Por mês","columns":["Data","Receita bruta","Pedidos","vs mês anterior"],"span":6},
     {"type":"chart","title":"Receita por categoria","span":6,"chart":{"sheet":"Por categoria","type":"column","highlight":"first"}},
     {"type":"insight","title":"O que isso diz","items":[{"text":"Suplementos e Dermocosméticos somam mais da metade da receita.","tone":"pos"},{"text":"Pedidos caíram 2%, compensados por ticket maior.","tone":"neg"}]}]}
 ]}
```
Se precisar escrever uma fórmula à mão: os dados começam na linha 6 (a linha 5 é o cabeçalho) e as colunas seguem a ordem de `columns`.

## 6. Revise antes de entregar
1. Leia os avisos da resposta do create_xlsx e corrija (coluna inexistente, cabeçalho repetido, aba vazia).
2. Rode `preview_document` no .xlsx: o LibreOffice recalcula as fórmulas, a prévia abre ao lado do chat e a ferramenta acusa erros (#REF!, #DIV/0!, #NOME?). Corrija e gere de novo.
3. Confira 2 ou 3 números na mão (um total, uma média, um %): fórmula sem erro ainda pode apontar para a coluna errada.
4. Entregue dizendo as abas, o que cada uma tem e quais células o usuário preenche.
