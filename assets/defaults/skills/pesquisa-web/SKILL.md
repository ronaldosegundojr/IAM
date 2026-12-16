---
name: pesquisa-web
description: Pesquisa e leitura de fontes externas (web_search/web_fetch, GitHub, Hugging Face, downloads e fallback com browser). Use só quando a resposta depender de dados atuais/externos, o usuário pedir ou houver URL/fato a conferir; cite fontes e não invente.
---

# Pesquisa e acesso à web

## Quando usar (e quando não usar)

- Use `web_search`/`web_fetch` quando: o usuário pedir; a resposta depender de informação externa/atual (versões, preços, notícias, lançamentos, APIs, documentação que pode mudar); houver uma URL para ler; ou você for afirmar um dado específico que não tem certeza.
- Não use para fatos estáveis do conhecimento geral, cálculos, opinião, resumo do que já está no contexto ou reescrita. Não repita uma busca/fetch cujo resultado você já tem; se os resultados não mudarem, pare.
- Se o usuário deu a URL, leia-a direto (não faça `web_search` para redescobri-la).
- Pesquisa profunda (relatório, comparação, "levantar tudo"): 2-4 buscas bem escolhidas e 2-5 fontes primárias; amplie só se faltar o dado principal ou as fontes divergirem. Consulta pontual: no máximo 1 busca e 1-2 páginas; muitas vezes só `web_fetch`.
- Se não conseguiu ler/verificar, diga o que faltou. Não preencha lacunas com memória como se fosse atual e não invente números, datas, versões, APIs, URLs ou citações.

## Ferramenta certa

- `web_search`: descobre URLs e snippets. Prefira fontes primárias; confira o snippet na página.
- `web_fetch`: lê uma URL (HTML→texto, JSON, texto). Bom para documentação, artigos, APIs, `raw.githubusercontent.com` e `huggingface.co/api/...`.
- `github`: use para repositórios, issues, PRs, arquivos e busca de código (`get_repo`, `get_file`, `api{method:"GET",path:"repos/.../releases/latest"}`). Não raspe a página HTML do GitHub para o que a API responde. Clone/arquivos locais: `bash` com git/gh.
- `models`: busca/baixa GGUFs do Hugging Face, lista arquivos e quantizações. Para outros metadados do Hugging Face, use a API via `web_fetch`; para a página do modelo, `web_fetch`. Confira licença e tamanho antes de baixar.
- Download direto (releases, modelos, datasets, anexos): `bash` com `curl.exe -L -o <arquivo> "<url>"` no Windows (ou `curl -L` no Linux). Não use `web_fetch` para binário; confira tamanho/hash e informe o caminho, sem despejar o binário no chat.
- `browser`: use quando `web_fetch` retornar 403/429, conteúdo vazio ou "ative JavaScript", quando a página exigir cookies/sessão/interação/cliques, ou para conferir um site dinâmico. Use o navegador próprio em headless para páginas públicas (veja a skill `navegador`). Para artigos, docs, APIs e raw, prefira `web_fetch`.
- Login, CAPTCHA, paywall ou conteúdo privado: peça ao usuário para entrar (ou use o navegador dele com a conta); não tente burlar. Página pública bloqueada: o fallback é o navegador próprio headless.
- Os MCPs de fetch/Playwright são opcionais; a ferramenta nativa cobre o uso normal.

## Exemplos de roteamento

- "Qual a versão mais recente do X?" → `web_search` até achar a fonte oficial; `web_fetch` na página de releases/API do GitHub; cite tag e data. Se sites secundários divergirem, priorize o oficial.
- "Informações do repositório dono/repo" → `github` com `get_repo` (e `get_file`/README se precisar).
- "Esse modelo no Hugging Face" → `web_fetch` em `https://huggingface.co/api/models/<repo>` ou `models` com `files`/`search`; para baixar, `models download` (GGUF) ou `curl -L`.
- "Baixe <url>" → `curl -L` no `bash`; depois confirme o arquivo e o tamanho.
- "Essa página não abre / está bloqueada" → tente `web_fetch` uma vez; se 403/429/JS/vazia, use `browser` (próprio/headless) para página pública; se pedir login, chame o usuário.
- "Pesquise sobre X" (relatório) → 2-4 boas buscas, fontes primárias, leia as principais e sintetize com URLs.

## Fontes e resposta

- Prefira documentação oficial, repositórios, site do fabricante e órgãos públicos; confira data/versão na página.
- Cite as URLs que você realmente leu. Se as fontes divergirem, mostre as duas e diga qual é mais confiável. Se não achou, diga.
- Responda com o achado principal primeiro, depois os detalhes. Termine com "Fontes:" listando título e URL quando usou a web.
