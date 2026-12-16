//! Ferramentas de orquestração: lista de tarefas, perguntar ao usuário, carregar skill, delegar a subagente.

use super::{arg_str, Category, Todo, Tool, ToolCtx};
use crate::types::{AgentEvent, ToolSpec};
use anyhow::{anyhow, Result};
use async_trait::async_trait;
use serde_json::{json, Value};

pub struct TodoWrite;
pub struct AskUser;
pub struct SkillTool;
pub struct TaskTool;
pub struct MemoryTool;
pub struct ChatSearch;

#[async_trait]
impl Tool for TodoWrite {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "todo_write".into(),
            description: "Mantém a lista de tarefas do trabalho atual (substitui a lista inteira). Use em tarefas com 3+ etapas; marque in_progress antes de começar cada item e completed ao terminar.".into(),
            parameters: json!({"type":"object","properties":{"todos":{"type":"array","items":{"type":"object","properties":{
                "content":{"type":"string"},"status":{"type":"string","enum":["pending","in_progress","completed"]}
            },"required":["content","status"]}}},"required":["todos"]}),
        }
    }
    fn category(&self) -> Category {
        Category::Meta
    }
    async fn run(&self, a: Value, ctx: &ToolCtx) -> Result<String> {
        let todos: Vec<Todo> = serde_json::from_value(a["todos"].clone())?;
        let view = todos
            .iter()
            .map(|t| {
                format!(
                    "{} {}",
                    match t.status.as_str() {
                        "completed" => "[x]",
                        "in_progress" => "[~]",
                        _ => "[ ]",
                    },
                    t.content
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        let _ = ctx.events.send(AgentEvent::Info {
            message: format!("Tarefas:\n{view}"),
        });
        *ctx.todos.lock().await = todos;
        Ok(format!("Lista atualizada:\n{view}"))
    }
}

#[async_trait]
impl Tool for AskUser {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "ask_user".into(),
            description: "Faz uma pergunta ao usuário quando uma decisão é dele e não dá para inferir. Opcionalmente ofereça opções.".into(),
            parameters: json!({"type":"object","properties":{
                "question":{"type":"string"},"options":{"type":"array","items":{"type":"string"}}
            },"required":["question"]}),
        }
    }
    fn category(&self) -> Category {
        Category::Meta
    }
    async fn run(&self, a: Value, ctx: &ToolCtx) -> Result<String> {
        let opts: Vec<String> = a["options"]
            .as_array()
            .map(|o| {
                o.iter()
                    .filter_map(|x| x.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        Ok(format!(
            "Resposta do usuário: {}",
            ctx.approver.ask(arg_str(&a, "question")?, &opts).await
        ))
    }
}

#[async_trait]
impl Tool for SkillTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "skill".into(),
            description: "Carrega as instruções completas de uma skill da lista 'Skills disponíveis'. Chame antes de executar uma tarefa que a skill cobre e siga as instruções retornadas.".into(),
            parameters: json!({"type":"object","properties":{"name":{"type":"string"},"args":{"type":"string"}},"required":["name"]}),
        }
    }
    fn category(&self) -> Category {
        Category::Meta
    }
    async fn run(&self, a: Value, ctx: &ToolCtx) -> Result<String> {
        let name = arg_str(&a, "name")?;
        let Some(s) = ctx.resources.skill(name) else {
            let q = name.to_lowercase();
            let hits: Vec<String> = ctx
                .resources
                .skills
                .iter()
                .filter(|k| {
                    k.name.to_lowercase().contains(&q) || k.description.to_lowercase().contains(&q)
                })
                .take(15)
                .map(|k| {
                    format!(
                        "- {}: {}",
                        k.name,
                        crate::types::truncate(k.description.split(". ").next().unwrap_or(""), 140)
                    )
                })
                .collect();
            return Ok(if hits.is_empty() {
                format!("nenhuma skill corresponde a '{name}'")
            } else {
                format!(
                    "Skills encontradas para '{name}' (chame de novo com o nome exato):\n{}",
                    hits.join("\n")
                )
            });
        };
        let mut files = vec![];
        for e in ignore::WalkBuilder::new(s.dir())
            .max_depth(Some(3))
            .build()
            .flatten()
        {
            if e.path().is_file() && e.path() != s.path {
                files.push(super::rel(&s.dir(), e.path()));
            }
        }
        Ok(format!(
            "# Skill: {}\nPasta base: {}\nArquivos de apoio: {}\n{}\n\n{}",
            s.name,
            s.dir().display(),
            if files.is_empty() {
                "nenhum".into()
            } else {
                files.join(", ")
            },
            a["args"]
                .as_str()
                .map(|x| format!("Argumentos: {x}"))
                .unwrap_or_default(),
            s.body()
        ))
    }
}

#[async_trait]
impl Tool for TaskTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "task".into(),
            description: "Delega uma subtarefa a um subagente com contexto próprio (ver 'Subagentes disponíveis'). \
                Útil para pesquisas amplas no código, investigações longas ou trabalho especializado. \
                O subagente não vê esta conversa: escreva um prompt completo. Ele devolve um relatório final. \
                Para trabalhos independentes, chame várias tasks na mesma resposta: elas rodam em paralelo."
                .into(),
            parameters: json!({"type":"object","properties":{
                "agent":{"type":"string","description":"Nome do subagente (padrão: general)"},
                "description":{"type":"string","description":"Resumo de 3-5 palavras"},
                "prompt":{"type":"string"}
            },"required":["prompt"]}),
        }
    }
    fn category(&self) -> Category {
        Category::Meta
    }
    async fn run(&self, a: Value, ctx: &ToolCtx) -> Result<String> {
        if ctx.depth >= 2 {
            return Ok(
                "limite de profundidade de subagentes atingido; faça a tarefa diretamente".into(),
            );
        }
        let name = a["agent"].as_str().unwrap_or("general");
        let def = ctx.resources.agent(name).cloned();
        if def.is_none() && name != "general" {
            return Err(anyhow!(
                "subagente '{name}' não existe. Disponíveis: general, {}",
                ctx.resources
                    .agents
                    .iter()
                    .map(|x| x.name.clone())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        crate::agent::run_subagent(ctx, def, arg_str(&a, "prompt")?).await
    }
}

#[async_trait]
impl Tool for MemoryTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "memory".into(),
            description: "Memória persistente entre conversas: action=add guarda um fato/preferência durável em ~/.iam/memory.md, list mostra, remove/replace corrigem; scope=global (padrão) ou projeto (pasta atual). Use quando o usuário pedir para lembrar de algo permanente; não guarde segredos, senhas nem dados temporários.".into(),
            parameters: json!({"type":"object","properties":{
                "action":{"type":"string","enum":["list","add","remove","replace"]},
                "text":{"type":"string","description":"Fato/preferência (add/remove)"},
                "old_text":{"type":"string","description":"Trecho a trocar (replace)"},
                "new_text":{"type":"string","description":"Novo texto (replace)"},
                "scope":{"type":"string","enum":["global","projeto"],"description":"global = todas as conversas; projeto = só esta pasta"}
            },"required":["action"]}),
        }
    }
    fn category(&self) -> Category {
        Category::Meta
    }
    async fn run(&self, a: Value, ctx: &ToolCtx) -> Result<String> {
        let action = arg_str(&a, "action")?;
        let scope = a["scope"].as_str().unwrap_or("global");
        match action {
            "list" => crate::memory::list(scope, &ctx.cwd),
            "add" => crate::memory::add(scope, &ctx.cwd, arg_str(&a, "text")?),
            "remove" => crate::memory::remove(scope, &ctx.cwd, arg_str(&a, "text")?),
            "replace" => crate::memory::replace(
                scope,
                &ctx.cwd,
                arg_str(&a, "old_text")?,
                a["new_text"].as_str().unwrap_or(""),
            ),
            other => Err(anyhow!("ação desconhecida: {other} (use list, add, remove ou replace)")),
        }
    }
}

fn snippet_around(text: &str, pos: usize, qlen: usize, radius: usize) -> String {
    let mut start = pos.saturating_sub(radius);
    while start > 0 && !text.is_char_boundary(start) {
        start -= 1;
    }
    let mut end = (pos + qlen + radius).min(text.len());
    while end < text.len() && !text.is_char_boundary(end) {
        end += 1;
    }
    let mut s = text[start..end].replace(['\n', '\r'], " ");
    s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if start > 0 {
        s = format!("…{s}");
    }
    if end < text.len() {
        s.push('…');
    }
    s
}

#[async_trait]
impl Tool for ChatSearch {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "chat_search".into(),
            description: "Procura por palavra-chave em conversas anteriores salvas, para lembrar ou retomar contexto entre chats. Retorna trechos com o id da conversa, título, data e mensagem. Use quando o usuário pedir para lembrar de algo de outro chat ou reutilizar decisões anteriores.".into(),
            parameters: json!({"type":"object","properties":{
                "query":{"type":"string","description":"Palavras-chave a procurar"},
                "limit":{"type":"integer","description":"Máximo de conversas (1 a 10; padrão 5)"}
            },"required":["query"]}),
        }
    }
    fn category(&self) -> Category {
        Category::Meta
    }
    async fn run(&self, a: Value, ctx: &ToolCtx) -> Result<String> {
        let query = arg_str(&a, "query")?.trim();
        if query.chars().count() < 2 {
            return Ok("query curta demais; use pelo menos 2 caracteres".into());
        }
        let q = query.to_lowercase();
        let limit = a["limit"].as_u64().unwrap_or(5).clamp(1, 10) as usize;
        let mut out: Vec<String> = vec![];
        for s in crate::session::list().into_iter().take(120) {
            let title_hit = s.title.to_lowercase().contains(&q);
            let mut hits: Vec<String> = vec![];
            for m in s.messages.iter() {
                if m.role == crate::types::Role::Tool {
                    continue;
                }
                let text = m.text();
                let lower = text.to_lowercase();
                if let Some(pos) = lower.find(&q) {
                    if !text.is_char_boundary(pos) {
                        continue;
                    }
                    let role = match m.role {
                        crate::types::Role::User => "usuário",
                        crate::types::Role::Assistant => "assistente",
                        _ => "sistema",
                    };
                    hits.push(format!("  [{}] {}", role, snippet_around(text, pos, q.len(), 180)));
                    if hits.len() >= 3 {
                        break;
                    }
                }
            }
            if !title_hit && hits.is_empty() {
                continue;
            }
            if title_hit && hits.is_empty() {
                hits.push("  (casou só no título)".into());
            }
            let title = s.title.replace(['\n', '\r'], " ");
            out.push(format!(
                "Conversa `{}` — \"{}\" ({}, {} mensagens)\n{}",
                s.id,
                title,
                s.updated,
                s.messages.len(),
                hits.join("\n")
            ));
            if out.len() >= limit {
                break;
            }
        }
        let _ = &ctx.cwd;
        Ok(if out.is_empty() {
            format!("Nenhuma conversa anterior encontrada para '{query}'.")
        } else {
            format!("Conversas encontradas para '{query}':\n\n{}", out.join("\n\n"))
        })
    }
}
