//! Ferramenta para o agente gerenciar modelos: listar, ver memória, buscar/baixar no Hugging Face, carregar e descarregar.

use super::{arg_str, Category, Tool, ToolCtx};
use crate::types::ToolSpec;
use anyhow::{bail, Result};
use async_trait::async_trait;
use serde_json::{json, Value};

pub struct ModelsTool;

#[async_trait]
impl Tool for ModelsTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "models".into(),
            description: "Gerencia LLMs locais. Ações: list (modelos disponíveis), ps (carregados na memória), system (RAM/VRAM livres), \
                search{query} (GGUF no Hugging Face), files{repo}, download{repo, quant?}, load{model, ctx?}, unload{model|all}. \
                model: 'lmstudio::chave', 'ollama::nome' ou 'gguf:nome'."
                .into(),
            parameters: json!({"type":"object","properties":{
                "action":{"type":"string","enum":["list","ps","system","search","files","download","load","unload"]},
                "query":{"type":"string"},"repo":{"type":"string"},"quant":{"type":"string"},
                "model":{"type":"string"},"ctx":{"type":"integer"}
            },"required":["action"]}),
        }
    }
    fn category(&self) -> Category {
        Category::Exec
    }
    fn subject(&self, a: &Value) -> String {
        format!(
            "{} {}",
            a["action"].as_str().unwrap_or(""),
            a["model"].as_str().or(a["repo"].as_str()).unwrap_or("")
        )
    }
    async fn run(&self, a: Value, ctx: &ToolCtx) -> Result<String> {
        let cfg = &ctx.cfg;
        Ok(match arg_str(&a, "action")? {
            "list" => {
                let mut out = vec![];
                for (n, r) in ctx.router.list_all().await {
                    if let Ok(ms) = r {
                        for m in ms.iter().take(40) {
                            out.push(format!(
                                "{n}::{}{}",
                                m.id,
                                if m.loaded == Some(true) {
                                    " (carregado)"
                                } else {
                                    ""
                                }
                            ));
                        }
                    }
                }
                for g in crate::gguf::scan(cfg) {
                    out.push(format!(
                        "{} {} {}{}",
                        g.id,
                        crate::gguf::human_size(g.size),
                        g.quant(),
                        if g.mmproj.is_some() { " visão" } else { "" }
                    ));
                }
                out.join("\n")
            }
            "ps" => serde_json::to_string_pretty(&crate::modelctl::ps(cfg).await)?,
            "system" => serde_json::to_string_pretty(&crate::sysmon::snapshot().await)?,
            "search" => crate::hub::search(arg_str(&a, "query")?, 15)
                .await?
                .iter()
                .map(|m| format!("{} ↓{} ♥{}", m.id, m.downloads, m.likes))
                .collect::<Vec<_>>()
                .join("\n"),
            "files" => crate::hub::files(arg_str(&a, "repo")?)
                .await?
                .iter()
                .map(|f| format!("{} {}", f.path, crate::gguf::human_size(f.size)))
                .collect::<Vec<_>>()
                .join("\n"),
            "download" => {
                let repo = arg_str(&a, "repo")?;
                let files = crate::hub::files(repo).await?;
                let pick = crate::hub::pick(&files, a["quant"].as_str(), true)?;
                let ev = ctx.events.clone();
                let mut paths = vec![];
                for f in &pick {
                    let name = f.path.clone();
                    let ev = ev.clone();
                    let p = crate::hub::download_file(cfg, repo, &f.path, &move |d, t, _s| {
                        if t > 0 && d * 10 / t != (d.saturating_sub(4 << 20)) * 10 / t {
                            let _ = ev.send(crate::types::AgentEvent::Info {
                                message: format!("baixando {name}: {}%", d * 100 / t),
                            });
                        }
                    })
                    .await?;
                    paths.push(p.display().to_string());
                }
                format!("baixado:\n{}", paths.join("\n"))
            }
            "load" => {
                crate::modelctl::load(
                    cfg,
                    arg_str(&a, "model")?,
                    a["ctx"].as_u64().map(|c| c as usize),
                )
                .await?
            }
            "unload" => crate::modelctl::unload(cfg, a["model"].as_str().unwrap_or("all")).await?,
            other => bail!("ação desconhecida: {other}"),
        })
    }
}
