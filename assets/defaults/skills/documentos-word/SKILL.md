---
name: documentos-word
description: Processo e padrão de design para documentos Word (.docx) profissionais - relatórios, propostas, atas, manuais - com capa, hierarquia de títulos, caixas de leitura, KPIs e tabelas. Use SEMPRE antes de create_docx.
---

# Documentos Word profissionais com create_docx

`create_docx` monta o documento a partir de blocos e já aplica tipografia, margens, cores, tabelas e rodapé com página. Não escreva python-docx.

## 1. Planeje
- **Tipo**: relatório (achados → recomendações), proposta (problema → solução → escopo → prazo → investimento), ata (participantes → decisões → pendências com responsável e prazo), manual (passo a passo numerado).
- **Mensagem principal em uma frase**: ela vira o título da capa ("A conversão caiu no Web e o App segurou o resultado"), não "Relatório semanal".
- **Seções**: de 3 a 7 `h1`. Cada uma abre com 1 parágrafo que diz a conclusão da seção.

## 2. Estrutura recomendada (relatório)
1. `cover`: kicker ("CHECK-IN DE DADOS · SEMANA 37"), title (conclusão), subtitle (o que o documento cobre), `meta_items` (Período, Comparação, Fonte).
2. `h1` "Resumo" + `kpis` (até 4 números com `delta`) + `p` com a leitura + `callout` "O QUE ISSO DIZ".
3. Seções de análise: `h1` → `p` → `table` ou `kpis` → `callout`.
4. `h1` "Recomendações" → `numbers` (cada item começa com **a ação em negrito**: o porquê).
5. `h2` "Fontes e premissas" → `bullets` curtos.

## 3. Regras de estética
- Parágrafos curtos (3 a 5 linhas). Mais que isso, quebre ou vire lista.
- Destaques com moderação: **negrito** para termos-chave, ==destaque== para o número principal, {+x%} e {-x%} para variações.
- Tabelas com até ~8 colunas. Coluna `comment` para "o que mostra". Use `note` para a fonte.
- Uma `callout` por seção, no máximo. Ela interpreta, não repete a tabela.
- `numbered: true` em relatórios longos (1., 1.1); `pagebreak` antes de seções grandes.
- Cores: `palette` pelo assunto ou `colors` da marca do usuário; `brand` no cabeçalho; `footer` com a fonte e a base dos dados.

## 4. Revise antes de entregar
1. Leia os avisos da resposta do create_docx.
2. Rode `preview_document` no .docx: a prévia abre ao lado do chat e a revisão visual aponta tabela quebrada, texto apertado e páginas vazias.
3. Corrija e gere de novo. Entregue com o caminho e um resumo do conteúdo.
