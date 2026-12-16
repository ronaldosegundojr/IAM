//! Pastas da conversa: o modelo pede acesso a uma pasta que o usuário citou no prompt
//! (ou troca a pasta principal) e o usuário aprova no cartão de permissão.
use super::{Approval, ApprovalReq, Category, Tool, ToolCtx};
use crate::types::{AgentEvent, ToolSpec};
use anyhow::{bail, Result};
use async_trait::async_trait;
use serde_json::{json, Value};
use std::path::PathBuf;

pub struct FoldersTool;

pub fn emit(ctx: &ToolCtx) {
    if let Ok(f) = ctx.folders.lock() {
        let _ = ctx.events.send(AgentEvent::Folders {
            main: f.main.display().to_string(),
            extra: f.extra.iter().map(|p| p.display().to_string()).collect(),
        });
    }
}

fn norm(p: &str, ctx: &ToolCtx) -> PathBuf {
    let t = p.trim().trim_matches('"').trim_matches('\'');
    let r = ctx.resolve(t);
    r.canonicalize().map(|c| PathBuf::from(dunce(&c))).unwrap_or(r)
}

/// tira o prefixo \\?\ que o canonicalize põe no Windows
fn dunce(p: &std::path::Path) -> String {
    let s = p.display().to_string();
    s.strip_prefix(r"\\?\").map(String::from).unwrap_or(s)
}

#[async_trait]
impl Tool for FoldersTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "folders".into(),
            description: "Pastas em que você trabalha nesta conversa. Quando o usuário citar uma pasta ou projeto (\"trabalhe em D:\\\\projetos\\\\loja\", \"use a pasta do yugidex\"), \
                peça acesso com action=add (o usuário aprova) e, se for o projeto principal, use main=true para que comandos e caminhos relativos rodem lá. \
                action=list mostra as pastas liberadas; action=remove tira uma extra. Pastas confiáveis da configuração já estão liberadas."
                .into(),
            parameters: json!({"type":"object","properties":{
                "action":{"type":"string","enum":["list","add","remove"]},
                "path":{"type":"string","description":"Caminho da pasta (absoluto, ~/... ou relativo à pasta atual)"},
                "main":{"type":"boolean","description":"true = vira a pasta principal (de trabalho) da conversa"},
                "reason":{"type":"string","description":"Para que você precisa da pasta (aparece no pedido ao usuário)"}
            },"required":["action"]}),
        }
    }
    fn category(&self) -> Category {
        Category::Meta
    }
    fn subject(&self, a: &Value) -> String {
        a["path"].as_str().unwrap_or("").into()
    }
    async fn run(&self, a: Value, ctx: &ToolCtx) -> Result<String> {
        let action = a["action"].as_str().unwrap_or("list");
        let list = |ctx: &ToolCtx| -> String {
            let f = ctx.folders.lock().unwrap().clone();
            let mut s = format!("Pasta principal: {}\n", f.main.display());
            if !f.extra.is_empty() {
                s += &format!("Pastas extras desta conversa: {}\n", f.extra.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(" · "));
            }
            if !ctx.cfg.workspace.trusted_dirs.is_empty() {
                s += &format!("Pastas confiáveis (todas as conversas): {}\n", ctx.cfg.workspace.trusted_dirs.join(" · "));
            }
            s
        };
        match action {
            "list" => Ok(list(ctx)),
            "remove" => {
                let p = norm(a["path"].as_str().unwrap_or(""), ctx);
                let mut f = ctx.folders.lock().unwrap();
                let before = f.extra.len();
                f.extra.retain(|x| !crate::permissions::is_inside(x, &p) || !crate::permissions::is_inside(&p, x));
                let removed = before != f.extra.len();
                drop(f);
                emit(ctx);
                Ok(if removed { format!("Removida: {}\n{}", p.display(), list(ctx)) } else { format!("{} não estava entre as extras.\n{}", p.display(), list(ctx)) })
            }
            "add" => {
                let raw = a["path"].as_str().unwrap_or("");
                if raw.trim().is_empty() {
                    bail!("informe path");
                }
                let p = norm(raw, ctx);
                if !p.is_dir() {
                    return Ok(format!(
                        "A pasta {} não existe (ou o disco está desconectado). Confira o caminho com o usuário; use list_dir ou find_files para procurar.",
                        p.display()
                    ));
                }
                let main = a["main"].as_bool().unwrap_or(false);
                // já liberada (principal, extra ou confiável): não pergunta
                if !ctx.is_allowed(&p) {
                    let reason = a["reason"].as_str().unwrap_or("");
                    let req = ApprovalReq {
                        tool: "folder_access".into(),
                        detail: format!(
                            "Dar acesso à pasta {}{}{}",
                            p.display(),
                            if main { " (como pasta principal da conversa)" } else { "" },
                            if reason.is_empty() { String::new() } else { format!("\nPara: {reason}") }
                        ),
                        act: crate::permissions::Act::Edit,
                        outside: true,
                        scope: p.display().to_string(),
                        wait_s: ctx.cfg.permissions.wait_s,
                    };
                    match ctx.approver.approve(&req).await {
                        Approval::Once | Approval::Mode(_) => {}
                        Approval::Always => {
                            // "Sempre": vira pasta confiável na configuração
                            if let Ok(mut c) = crate::config::Config::load(&ctx.cwd) {
                                let s = p.display().to_string();
                                if !c.workspace.trusted_dirs.contains(&s) {
                                    c.workspace.trusted_dirs.push(s);
                                    let _ = c.save();
                                }
                            }
                        }
                        Approval::Deny => return Ok(format!("O usuário não liberou a pasta {}. Não trabalhe nela; pergunte como seguir.", p.display())),
                        Approval::Timeout => return Ok(format!("Sem resposta do usuário sobre a pasta {}: não liberei. Siga com o que dá e avise no final.", p.display())),
                    }
                }
                {
                    let mut f = ctx.folders.lock().unwrap();
                    if main {
                        let old = f.main.clone();
                        if old != p && !old.as_os_str().is_empty() && !f.extra.contains(&old) {
                            f.extra.push(old);
                        }
                        f.extra.retain(|x| x != &p);
                        f.main = p.clone();
                    } else if f.main != p && !f.extra.contains(&p) {
                        f.extra.push(p.clone());
                    }
                }
                emit(ctx);
                Ok(format!(
                    "Pasta liberada: {}{}\n{}",
                    p.display(),
                    if main { " (agora é a pasta principal: comandos e caminhos relativos rodam nela a partir do próximo passo)" } else { "" },
                    list(ctx)
                ))
            }
            other => bail!("ação desconhecida: {other} (use list, add ou remove)"),
        }
    }
}
