---
name: diagramas
description: Criar diagramas visuais - ER de banco de dados, fluxogramas, arquitetura de sistemas, grafos de nós, mapas mentais e organogramas, coloridos ou monocromáticos. Use quando o usuário pedir diagrama, esquema visual, fluxo, nós ou mapa.
---

# Diagramas

Use `create_diagram` com `path` (extensão define o formato: .png para ver/compartilhar, .svg para editar, .pdf para imprimir, .mmd para Mermaid) e `spec`.

Escolha do tipo
- Banco de dados → `{"type":"er","tables":[...]}` (colunas com `pk`, `fk: "tabela.coluna"`, `type`). Banco real → ferramenta `sql` action=schema.
- Processo/decisão → nós com `shape`: `pill` (início/fim), `rect` (ação), `diamond` (decisão), `note`; arestas com `label` ("sim"/"não").
- Arquitetura → `direction: "LR"`, `groups` para camadas (cliente, backend, dados), `db` para bancos, `pill` para serviços externos, arestas `dashed` para fluxos assíncronos.
- Hierarquia (organograma, mapa mental) → `direction: "TB"`, arestas do pai para os filhos.

Cores
- Padrão: paleta `oceano`. Outras: esmeralda, grafite, corporativo, terra, violeta, mono.
- Sem cor (impressão, documentação técnica): `"colored": false`.
- Use cor com significado: um grupo por cor, destaque (`color`) só para o nó crítico. Mais de 5 cores vira ruído.

Qualidade
- Rótulos curtos (2-4 palavras); detalhes em quebra de linha `\n`.
- Até ~25 nós por diagrama; acima disso, divida em diagramas por área.
- Depois de gerar o .png, confira com a ferramenta vision se houver modelo de visão, ou abra o arquivo.
