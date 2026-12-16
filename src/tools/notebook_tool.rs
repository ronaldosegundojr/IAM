//! Ferramentas dos notebooks (RAG): buscar, ler por partes e adicionar fontes.

use super::{arg_str, Category, Tool, ToolCtx};
use crate::types::ToolSpec;
use anyhow::{bail, Result};
use async_trait::async_trait;
use serde_json::{json, Value};

fn attached(ctx: &ToolCtx) -> Vec<String> {
    ctx.notebooks.lock().unwrap().clone()
}

pub struct NotebookSearch;
pub struct NotebookRead;
pub struct NotebookAdd;

#[async_trait]
impl Tool for NotebookSearch {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "notebook_search".into(),
            description: "Busca trechos nas fontes dos notebooks anexados à conversa (PDFs, documentos, planilhas…). \
                Use palavras-chave ou uma pergunta. Devolve trechos numerados com fonte, página e número do trecho; \
                cite-os na resposta. Faça várias buscas com termos diferentes quando a primeira não bastar."
                .into(),
            parameters: json!({"type":"object","properties":{
                "query":{"type":"string"},
                "k":{"type":"integer","description":"quantos trechos (padrão 6, máx. 20)"},
                "source":{"type":"string","description":"opcional: limitar a uma fonte (nome)"}
            },"required":["query"]}),
        }
    }
    fn category(&self) -> Category {
        Category::Read
    }
    async fn run(&self, a: Value, ctx: &ToolCtx) -> Result<String> {
        let ids = attached(ctx);
        if ids.is_empty() {
            bail!("nenhum notebook anexado a esta conversa");
        }
        let q = arg_str(&a, "query")?;
        let k = a["k"].as_u64().unwrap_or(6).clamp(1, 20) as usize;
        let only = a["source"].as_str().map(crate::notebook::fold);
        let hits = crate::notebook::search(&ctx.cfg, Some(&ctx.router), &ids, q, if only.is_some() { 80 } else { k }).await?;
        let hits: Vec<_> = hits
            .into_iter()
            .filter(|h| only.as_ref().map(|o| crate::notebook::fold(&h.source).contains(o)).unwrap_or(true))
            .take(k)
            .collect();
        if hits.is_empty() {
            return Ok("nenhum trecho encontrado; tente outras palavras".into());
        }
        let mut out = String::new();
        for (i, h) in hits.iter().enumerate() {
            out.push_str(&format!("[{}] {}\n{}\n\n", i + 1, h.label(), h.text));
        }
        Ok(out)
    }
}

#[async_trait]
impl Tool for NotebookRead {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "notebook_read".into(),
            description: "Lê uma fonte dos notebooks anexados por partes, em ordem (para resumir um documento inteiro \
                ou ler o que vem antes/depois de um trecho). from = número do trecho inicial (1 = início)."
                .into(),
            parameters: json!({"type":"object","properties":{
                "source":{"type":"string","description":"nome (ou parte do nome) da fonte"},
                "from":{"type":"integer","description":"trecho inicial, padrão 1"},
                "count":{"type":"integer","description":"quantos trechos, padrão 4, máx. 12"}
            },"required":["source"]}),
        }
    }
    fn category(&self) -> Category {
        Category::Read
    }
    async fn run(&self, a: Value, ctx: &ToolCtx) -> Result<String> {
        let ids = attached(ctx);
        if ids.is_empty() {
            bail!("nenhum notebook anexado a esta conversa");
        }
        let from = a["from"].as_u64().unwrap_or(1).max(1) as usize - 1;
        let count = a["count"].as_u64().unwrap_or(4).clamp(1, 12) as usize;
        crate::notebook::read(&ids, arg_str(&a, "source")?, from, count)
    }
}

#[async_trait]
impl Tool for NotebookAdd {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "notebook_add".into(),
            description: "Adiciona fontes a um notebook: arquivos do disco (paths) ou um texto (text + name, por exemplo \
                o conteúdo de uma página que você baixou). notebook = nome do notebook; se não existir, é criado e \
                anexado à conversa."
                .into(),
            parameters: json!({"type":"object","properties":{
                "notebook":{"type":"string"},
                "paths":{"type":"array","items":{"type":"string"}},
                "text":{"type":"string"},"name":{"type":"string"}
            },"required":["notebook"]}),
        }
    }
    fn category(&self) -> Category {
        Category::Write
    }
    fn subject(&self, a: &Value) -> String {
        format!("notebook {}", a["notebook"].as_str().unwrap_or(""))
    }
    async fn run(&self, a: Value, ctx: &ToolCtx) -> Result<String> {
        let nb = crate::notebook::create(arg_str(&a, "notebook")?)?;
        let mut out = vec![];
        for p in a["paths"].as_array().cloned().unwrap_or_default() {
            let p = ctx.resolve(p.as_str().unwrap_or(""));
            match crate::notebook::add_file(&nb.id, &p, None, Some(ctx)).await {
                Ok(s) => out.push(format!("{}: {} trechos{}", s.name, s.chunks, s.note.map(|n| format!(" ({n})")).unwrap_or_default())),
                Err(e) => out.push(format!("{}: erro: {e}", p.display())),
            }
        }
        if let Some(t) = a["text"].as_str() {
            let name = a["name"].as_str().unwrap_or("texto");
            let s = crate::notebook::add_text(&nb.id, name, t).await?;
            out.push(format!("{}: {} trechos", s.name, s.chunks));
        }
        {
            let mut g = ctx.notebooks.lock().unwrap();
            if !g.contains(&nb.id) {
                g.push(nb.id.clone());
            }
        }
        if crate::notebook::find(&nb.id).is_ok() && ctx.cfg.roles.embedding.is_some() {
            let _ = crate::notebook::embed_pending(&ctx.cfg, &ctx.router, &nb.id, |_, _| {}).await;
        }
        Ok(format!("notebook \"{}\" (anexado à conversa):\n{}", nb.name, out.join("\n")))
    }
}
