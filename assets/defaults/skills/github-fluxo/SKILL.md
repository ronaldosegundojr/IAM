---
name: github-fluxo
description: Fluxo de trabalho com Git e GitHub - clonar, criar branch, commitar, abrir PR, revisar issues. Use quando o usuário mencionar GitHub, repositório, PR, issue, commit ou branch.
---

# Git e GitHub

- Ferramenta `github` para a API (repos, issues, PRs, arquivos, busca). Para operações locais use `bash` com `git` (e `gh` se estiver instalado).
- Antes de commitar: `git status` e `git diff` para conferir o que entra. Mensagem no imperativo, curta, explicando o porquê.
- Nunca faça `push --force`, apague branches remotas ou feche issues sem confirmação explícita do usuário.
- Não commite segredos (.env, chaves, tokens). Se aparecerem no diff, avise.
- Para PR: crie branch `feat/...` ou `fix/...`, commit, `git push -u origin branch`, depois `github` action=create_pr com título e descrição do que mudou e como testar.
- Repositório do usuário no GitHub: confira com `github` action=whoami.
