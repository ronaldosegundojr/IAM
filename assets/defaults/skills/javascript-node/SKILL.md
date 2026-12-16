---
name: javascript-node
description: Projetos JavaScript/TypeScript com Node.js - APIs (Express/Fastify), scripts, CLIs, pacotes npm, testes. Use com package.json, arquivos .js/.ts/.mjs ou erros do Node.
---

# JavaScript / Node.js

- Gerenciador: respeite o lockfile existente (package-lock → npm, pnpm-lock → pnpm, yarn.lock → yarn, bun.lockb → bun).
- Novo projeto TS: `npm init -y`, `npm i -D typescript tsx @types/node`, `npx tsc --init`. Rodar: `npx tsx src/index.ts`.
- Prefira ES Modules (`"type": "module"`), `async/await`, `fetch` nativo (Node 18+).
- API: Fastify ou Express; validação com zod; variáveis com `.env` (dotenv) fora do git.
- Testes: vitest (`npx vitest run`) ou `node --test`. Lint/format: eslint + prettier se o projeto usa.
- No Windows, scripts do package.json rodam no cmd: evite `rm -rf`, use `rimraf` ou comandos node.
- Antes de concluir, rode `npm run build` e/ou os testes.
