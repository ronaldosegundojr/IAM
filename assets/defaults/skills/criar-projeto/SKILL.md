---
name: criar-projeto
description: Cria um projeto de software completo do zero (estrutura de pastas, código, dependências, build e README). Use quando o usuário pedir para criar, iniciar ou gerar um app, site, API, CLI, jogo ou biblioteca.
---

# Criar projeto

1. Confirme o essencial só se faltar: linguagem/stack, onde criar a pasta e o objetivo principal. Se o usuário já disse, não pergunte.
2. Monte a lista de tarefas com `todo_write` (estrutura, código, dependências, build, teste, README).
3. Prefira o gerador oficial da stack quando existir, rodando com `bash` e sem modo interativo:
   - Rust: `cargo new nome` · Node/TS: `npm create vite@latest nome -- --template react-ts` · Python: `uv init nome` (ou venv + requirements.txt)
   - Godot, Expo, Laravel, etc.: use o CLI oficial com flags não interativas.
4. Escreva os arquivos com `write_file`. Mantenha cada arquivo coeso; não gere arquivos vazios de enfeite.
5. Instale dependências e rode o build ou os testes. Corrija os erros até compilar.
6. Crie `.gitignore` e um README curto (como instalar, rodar e testar). Se o usuário quiser, `git init` e primeiro commit.
7. No fim, diga em 2-4 linhas o que foi criado, como rodar e o que ficou pendente.

Regras
- No Windows o terminal é PowerShell: use `;` para encadear e `$env:VAR` para variáveis.
- Nunca deixe placeholders como "TODO: implementar" no caminho principal sem avisar o usuário.
