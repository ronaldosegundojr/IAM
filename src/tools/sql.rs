//! Banco de dados: SQLite, MySQL/MariaDB e PostgreSQL via sqlx.
//! Ações: query (executa SQL), schema (lê tabelas/colunas/chaves e opcionalmente gera o diagrama ER).

use super::{arg_str, Category, Tool, ToolCtx};
use crate::types::{truncate, ToolSpec};
use anyhow::{anyhow, bail, Result};
use async_trait::async_trait;
use serde_json::{json, Value};
use sqlx::any::{AnyPoolOptions, AnyRow};
use sqlx::{Column, Row};

pub struct Sql;

pub fn is_mutating(a: &Value) -> bool {
    if a["action"].as_str() == Some("schema") {
        return false;
    }
    let q = a["sql"].as_str().unwrap_or("").trim_start().to_lowercase();
    ![
        "select",
        "with",
        "show",
        "describe",
        "desc ",
        "explain",
        "pragma table_info",
        "pragma foreign_key_list",
        "pragma index_list",
    ]
    .iter()
    .any(|p| q.starts_with(p))
}

fn normalize_url(ctx: &ToolCtx, url: &str) -> String {
    let u = url.trim();
    if u.starts_with("mysql://")
        || u.starts_with("mariadb://")
        || u.starts_with("postgres://")
        || u.starts_with("postgresql://")
    {
        return u.replacen("mariadb://", "mysql://", 1);
    }
    let path = u
        .trim_start_matches("sqlite://")
        .trim_start_matches("sqlite:");
    let (p, q) = path.split_once('?').unwrap_or((path, ""));
    let full = ctx.resolve(p);
    let q = if q.is_empty() {
        "mode=rwc".to_string()
    } else {
        q.to_string()
    };
    format!(
        "sqlite://{}?{q}",
        full.display().to_string().replace('\\', "/")
    )
}

fn cell(row: &AnyRow, i: usize) -> Value {
    if let Ok(v) = row.try_get::<Option<i64>, _>(i) {
        return v.map(Value::from).unwrap_or(Value::Null);
    }
    if let Ok(v) = row.try_get::<Option<f64>, _>(i) {
        return v.map(Value::from).unwrap_or(Value::Null);
    }
    if let Ok(v) = row.try_get::<Option<String>, _>(i) {
        return v.map(Value::from).unwrap_or(Value::Null);
    }
    if let Ok(v) = row.try_get::<Option<bool>, _>(i) {
        return v.map(Value::from).unwrap_or(Value::Null);
    }
    if let Ok(v) = row.try_get::<Option<Vec<u8>>, _>(i) {
        return v
            .map(|b| Value::from(String::from_utf8_lossy(&b).to_string()))
            .unwrap_or(Value::Null);
    }
    Value::from("?")
}

async fn pool(url: &str) -> Result<sqlx::AnyPool> {
    sqlx::any::install_default_drivers();
    AnyPoolOptions::new()
        .max_connections(2)
        .acquire_timeout(std::time::Duration::from_secs(15))
        .connect(url)
        .await
        .map_err(|e| anyhow!("conexão falhou: {e}"))
}

async fn rows(p: &sqlx::AnyPool, q: &str) -> Result<(Vec<String>, Vec<Vec<Value>>)> {
    let rs: Vec<AnyRow> = sqlx::query(q).fetch_all(p).await?;
    let cols = rs
        .first()
        .map(|r| r.columns().iter().map(|c| c.name().to_string()).collect())
        .unwrap_or_default();
    Ok((
        cols,
        rs.iter()
            .map(|r| (0..r.columns().len()).map(|i| cell(r, i)).collect())
            .collect(),
    ))
}

fn s(v: &Value) -> String {
    match v {
        Value::String(x) => x.clone(),
        Value::Null => String::new(),
        o => o.to_string(),
    }
}

/// Lê o esquema e devolve no formato de spec do diagrama ER: {"type":"er","tables":[...]}
pub async fn schema(url: &str) -> Result<Value> {
    let p = pool(url).await?;
    let mut tables: Vec<Value> = vec![];
    if url.starts_with("sqlite:") {
        let (_, names) = rows(&p, "SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name").await?;
        for n in names {
            let t = s(&n[0]);
            let (_, cols) = rows(
                &p,
                &format!("SELECT name, type, \"notnull\", pk FROM pragma_table_info('{t}')"),
            )
            .await?;
            let (_, fks) = rows(
                &p,
                &format!("SELECT \"from\", \"table\", \"to\" FROM pragma_foreign_key_list('{t}')"),
            )
            .await?;
            let columns: Vec<Value> = cols
                .iter()
                .map(|c| {
                    let name = s(&c[0]);
                    let fk = fks.iter().find(|f| s(&f[0]) == name).map(|f| format!("{}.{}", s(&f[1]), if s(&f[2]).is_empty() { "id".into() } else { s(&f[2]) }));
                    json!({"name": name, "type": s(&c[1]), "nullable": c[2] != json!(1), "pk": c[3].as_i64().unwrap_or(0) > 0, "fk": fk})
                })
                .collect();
            tables.push(json!({"name": t, "columns": columns}));
        }
    } else if url.starts_with("mysql:") {
        let (_, cols) = rows(
            &p,
            "SELECT CAST(TABLE_NAME AS CHAR), CAST(COLUMN_NAME AS CHAR), CAST(COLUMN_TYPE AS CHAR), CAST(IS_NULLABLE AS CHAR), CAST(COLUMN_KEY AS CHAR) \
             FROM information_schema.COLUMNS WHERE TABLE_SCHEMA = DATABASE() ORDER BY TABLE_NAME, ORDINAL_POSITION",
        )
        .await?;
        let (_, fks) = rows(
            &p,
            "SELECT CAST(TABLE_NAME AS CHAR), CAST(COLUMN_NAME AS CHAR), CAST(REFERENCED_TABLE_NAME AS CHAR), CAST(REFERENCED_COLUMN_NAME AS CHAR) \
             FROM information_schema.KEY_COLUMN_USAGE WHERE TABLE_SCHEMA = DATABASE() AND REFERENCED_TABLE_NAME IS NOT NULL",
        )
        .await?;
        let mut order: Vec<String> = vec![];
        let mut map: std::collections::HashMap<String, Vec<Value>> = Default::default();
        for c in cols {
            let t = s(&c[0]);
            if !order.contains(&t) {
                order.push(t.clone());
            }
            let fk = fks
                .iter()
                .find(|f| s(&f[0]) == t && s(&f[1]) == s(&c[1]))
                .map(|f| format!("{}.{}", s(&f[2]), s(&f[3])));
            map.entry(t).or_default().push(json!({"name": s(&c[1]), "type": s(&c[2]), "nullable": s(&c[3]) == "YES", "pk": s(&c[4]) == "PRI", "unique": s(&c[4]) == "UNI", "fk": fk}));
        }
        for t in order {
            tables.push(json!({"name": t, "columns": map.remove(&t).unwrap_or_default()}));
        }
    } else {
        let (_, cols) = rows(
            &p,
            "SELECT c.table_name::text, c.column_name::text, c.data_type::text, c.is_nullable::text, \
               COALESCE((SELECT 'PRI' FROM information_schema.table_constraints tc JOIN information_schema.key_column_usage k \
                 ON tc.constraint_name = k.constraint_name AND tc.table_schema = k.table_schema \
                 WHERE tc.constraint_type = 'PRIMARY KEY' AND k.table_name = c.table_name AND k.column_name = c.column_name AND k.table_schema = c.table_schema LIMIT 1), '') \
             FROM information_schema.columns c WHERE c.table_schema = 'public' ORDER BY c.table_name, c.ordinal_position",
        )
        .await?;
        let (_, fks) = rows(
            &p,
            "SELECT kcu.table_name::text, kcu.column_name::text, ccu.table_name::text, ccu.column_name::text \
             FROM information_schema.table_constraints tc \
             JOIN information_schema.key_column_usage kcu ON tc.constraint_name = kcu.constraint_name AND tc.table_schema = kcu.table_schema \
             JOIN information_schema.constraint_column_usage ccu ON ccu.constraint_name = tc.constraint_name AND ccu.table_schema = tc.table_schema \
             WHERE tc.constraint_type = 'FOREIGN KEY' AND tc.table_schema = 'public'",
        )
        .await?;
        let mut order: Vec<String> = vec![];
        let mut map: std::collections::HashMap<String, Vec<Value>> = Default::default();
        for c in cols {
            let t = s(&c[0]);
            if !order.contains(&t) {
                order.push(t.clone());
            }
            let fk = fks
                .iter()
                .find(|f| s(&f[0]) == t && s(&f[1]) == s(&c[1]))
                .map(|f| format!("{}.{}", s(&f[2]), s(&f[3])));
            map.entry(t).or_default().push(json!({"name": s(&c[1]), "type": s(&c[2]), "nullable": s(&c[3]) == "YES", "pk": s(&c[4]) == "PRI", "fk": fk}));
        }
        for t in order {
            tables.push(json!({"name": t, "columns": map.remove(&t).unwrap_or_default()}));
        }
    }
    p.close().await;
    Ok(json!({"type": "er", "tables": tables}))
}

fn table_text(cols: &[String], data: &[Vec<Value>], max: usize) -> String {
    if cols.is_empty() {
        return "(nenhuma linha)".into();
    }
    let mut out = format!(
        "| {} |\n|{}|\n",
        cols.join(" | "),
        cols.iter().map(|_| "---").collect::<Vec<_>>().join("|")
    );
    for r in data.iter().take(max) {
        out.push_str(&format!(
            "| {} |\n",
            r.iter()
                .map(|v| truncate(&s(v).replace('|', "\\|").replace('\n', " "), 200))
                .collect::<Vec<_>>()
                .join(" | ")
        ));
    }
    if data.len() > max {
        out.push_str(&format!("… {} linhas no total\n", data.len()));
    }
    out
}

#[async_trait]
impl Tool for Sql {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "sql".into(),
            description: "Conecta a bancos SQLite, MySQL/MariaDB e PostgreSQL. \
                action=query{url, sql}: executa SQL (vários comandos separados por ';' rodam em sequência) e devolve tabela markdown. \
                action=schema{url, diagram_path?, palette?, colored?}: lê tabelas, colunas, PK e FK; com diagram_path gera o diagrama ER (.svg/.png/.pdf/.html/.mmd). \
                url: caminho de arquivo .db/.sqlite (criado se não existir), sqlite://..., mysql://usuario:senha@host:3306/banco, postgres://usuario:senha@host/banco."
                .into(),
            parameters: json!({"type":"object","properties":{
                "action":{"type":"string","enum":["query","schema"]},
                "url":{"type":"string"},"sql":{"type":"string"},
                "max_rows":{"type":"integer"},"diagram_path":{"type":"string"},
                "palette":{"type":"string"},"colored":{"type":"boolean"},"title":{"type":"string"}
            },"required":["action","url"]}),
        }
    }
    fn category(&self) -> Category {
        Category::Exec
    }
    fn subject(&self, a: &Value) -> String {
        let u = a["url"].as_str().unwrap_or("");
        let safe = regex::Regex::new(r"://([^:/@]+):[^@]+@")
            .unwrap()
            .replace(u, "://$1:***@")
            .to_string();
        format!(
            "{} {}",
            safe,
            truncate(a["sql"].as_str().unwrap_or(""), 300)
        )
    }
    async fn run(&self, a: Value, ctx: &ToolCtx) -> Result<String> {
        let url = normalize_url(ctx, arg_str(&a, "url")?);
        match arg_str(&a, "action")? {
            "schema" => {
                let mut spec = schema(&url).await?;
                let n = spec["tables"].as_array().map(|t| t.len()).unwrap_or(0);
                let mut out = format!("{n} tabelas\n");
                for t in spec["tables"].as_array().cloned().unwrap_or_default() {
                    out.push_str(&format!(
                        "\n{}: {}",
                        t["name"].as_str().unwrap_or(""),
                        t["columns"]
                            .as_array()
                            .map(|c| c
                                .iter()
                                .map(|c| format!(
                                    "{} {}{}{}",
                                    c["name"].as_str().unwrap_or(""),
                                    c["type"].as_str().unwrap_or(""),
                                    if c["pk"] == true { " PK" } else { "" },
                                    c["fk"]
                                        .as_str()
                                        .map(|f| format!(" → {f}"))
                                        .unwrap_or_default()
                                ))
                                .collect::<Vec<_>>()
                                .join(", "))
                            .unwrap_or_default()
                    ));
                }
                if let Some(dp) = a["diagram_path"].as_str() {
                    spec["palette"] = a["palette"].clone();
                    spec["colored"] = a["colored"].clone();
                    spec["title"] = a["title"].clone();
                    let r =
                        crate::diagram::save(&spec, &ctx.resolve(dp), &ctx.cfg.browser.chrome_path)
                            .await?;
                    out.push_str(&format!("\n\n{r}"));
                }
                Ok(out)
            }
            "query" => {
                let q = arg_str(&a, "sql")?;
                let p = pool(&url).await?;
                let max = a["max_rows"].as_u64().unwrap_or(200) as usize;
                let stmts: Vec<&str> = q
                    .split(';')
                    .map(|x| x.trim())
                    .filter(|x| !x.is_empty())
                    .collect();
                let mut out = String::new();
                for st in &stmts {
                    let low = st.to_lowercase();
                    let returns = [
                        "select", "with", "show", "describe", "desc ", "explain", "pragma",
                    ]
                    .iter()
                    .any(|p| low.starts_with(p))
                        || low.contains(" returning ");
                    if returns {
                        let (cols, data) = rows(&p, st).await?;
                        out.push_str(&table_text(&cols, &data, max));
                    } else {
                        let r = sqlx::query(st).execute(&p).await?;
                        out.push_str(&format!("ok: {} linha(s) afetada(s)\n", r.rows_affected()));
                    }
                }
                p.close().await;
                if stmts.is_empty() {
                    bail!("SQL vazio");
                }
                Ok(out)
            }
            other => bail!("ação desconhecida: {other}"),
        }
    }
}
