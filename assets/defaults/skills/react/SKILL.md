---
name: react
description: Interfaces React (Vite, Next.js), componentes, estado, rotas, estilização com Tailwind/CSS e integração com APIs. Use ao criar ou mudar telas e componentes .jsx/.tsx para web.
---

# React (web)

- Novo app: `npm create vite@latest nome -- --template react-ts` (SPA) ou `npx create-next-app@latest nome --ts --eslint --app --no-src-dir --import-alias "@/*"` (fullstack/SSR).
- Componentes funcionais + hooks; um componente por arquivo; props tipadas em TypeScript.
- Estado: `useState`/`useReducer` local; dados do servidor com TanStack Query; global só quando necessário (Zustand).
- Estilo: Tailwind se já existir no projeto; senão CSS Modules. Cuide de responsividade e acessibilidade (labels, alt, foco visível, contraste).
- Formulários: react-hook-form + zod. Rotas (Vite): react-router.
- Verifique com `npm run build` e, se houver, `npm test`. Para ver a tela, rode `npm run dev` em segundo plano (bash background=true) e abra com a ferramenta browser.
