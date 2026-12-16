---
name: sql-bancos
description: Modelagem e consultas SQL em SQLite, MySQL/MariaDB e PostgreSQL - criar esquemas, migrações, índices, consultas, análise de dados e diagramas ER. Use ao lidar com bancos de dados, arquivos .sql/.db ou pedidos de esquema.
---

# SQL e bancos de dados

Ferramenta `sql`
- `action=schema` lê tabelas, colunas, PK e FK; com `diagram_path` gera o diagrama ER (.png/.svg/.pdf/.mmd).
- `action=query` executa SQL (vários comandos separados por `;`). Comandos que alteram dados pedem permissão.
- URLs: `dados.db` (SQLite, criado se não existir), `mysql://usuario:senha@localhost:3306/banco`, `postgres://usuario:senha@localhost/banco`.

Modelagem
- Chave primária em toda tabela (`id INTEGER PRIMARY KEY` no SQLite, `BIGINT AUTO_INCREMENT` no MySQL, `BIGSERIAL`/`GENERATED ALWAYS AS IDENTITY` no Postgres).
- Nomes em snake_case, tabelas no plural, FK como `<tabela_singular>_id` com `REFERENCES` e índice.
- Tipos certos: dinheiro em `DECIMAL(12,2)`/`NUMERIC` (nunca float), datas em `DATE`/`TIMESTAMP` (SQLite: texto ISO-8601).
- `NOT NULL` e `UNIQUE` onde a regra de negócio exige; `created_at`/`updated_at` em tabelas de negócio.
- Normalize até a 3FN; desnormalize só com motivo (relatórios, performance medida).

Boas práticas
- Antes de UPDATE/DELETE, rode o SELECT equivalente para ver o que será afetado; use transação (`BEGIN; ... COMMIT;`).
- Nunca concatene entrada de usuário em SQL dentro de código de aplicação: use parâmetros (`?`, `$1`, `%s`).
- Para consultas lentas: `EXPLAIN` / `EXPLAIN QUERY PLAN` e índices nas colunas de filtro e junção.
- Migrações versionadas em arquivos `migrations/001_init.sql`, `002_...sql`.

Diagrama do esquema
- Banco existente: `sql` action=schema com diagram_path.
- Esquema novo: escreva o SQL, crie num SQLite de rascunho (`rascunho.db`) e gere o diagrama, ou use `create_diagram` com `tables`.
