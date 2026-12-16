---
description: Cria branch, commit, push e abre um Pull Request no GitHub
argument-hint: título do PR
---
Crie uma branch a partir das mudanças atuais (se ainda estiver na main), faça commit, `git push -u origin <branch>` e abra um PR com a ferramenta github (action=create_pr) com o título "$ARGUMENTS" e descrição do que mudou e como testar. Confirme comigo antes do push.
