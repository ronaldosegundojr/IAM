//! Visão delegada: o modelo principal (mesmo sem visão) manda imagens para o modelo de visão
//! configurado em roles.vision, que é carregado sob demanda ao lado do principal.

use super::{Category, Tool, ToolCtx};
use crate::types::ToolSpec;
use anyhow::{anyhow, bail, Result};
use async_trait::async_trait;
use base64::Engine;
use serde_json::{json, Value};
use std::path::Path;

pub struct Vision;

pub const IMAGE_EXT: &[&str] = &["png", "jpg", "jpeg", "webp", "gif", "bmp"];

fn mime(p: &str) -> &'static str {
    let l = p.to_lowercase();
    if l.ends_with(".png") {
        "image/png"
    } else if l.ends_with(".webp") {
        "image/webp"
    } else if l.ends_with(".gif") {
        "image/gif"
    } else if l.ends_with(".bmp") {
        "image/bmp"
    } else {
        "image/jpeg"
    }
}

pub async fn load_image(src: &str, base: &Path) -> Result<(String, String)> {
    let bytes = if src.starts_with("http://") || src.starts_with("https://") {
        reqwest::get(src).await?.bytes().await?.to_vec()
    } else {
        let p = Path::new(src);
        let p = if p.is_absolute() {
            p.to_path_buf()
        } else {
            base.join(p)
        };
        tokio::fs::read(&p)
            .await
            .map_err(|e| anyhow!("não consegui ler a imagem {}: {e}", p.display()))?
    };
    if bytes.len() > 20 * 1024 * 1024 {
        bail!("imagem maior que 20 MB: {src}");
    }
    Ok((
        mime(src).into(),
        base64::engine::general_purpose::STANDARD.encode(bytes),
    ))
}

/// Resolve o modelo de visão: roles.vision, senão o próprio modelo principal.
pub async fn describe(
    ctx: &ToolCtx,
    images: &[String],
    question: &str,
) -> Result<(String, String)> {
    if ctx.vision_off.load(std::sync::atomic::Ordering::Relaxed) {
        anyhow::bail!("a visão está desligada nesta conversa (botão Visão no chat)");
    }
    let Some(spec) = ctx.cfg.vision_model_for(&ctx.model) else {
        anyhow::bail!("a visão está desativada (Ajustes › Papéis, ou /vision on no terminal)");
    };
    let (ep, model) = ctx.router.resolve(&spec).await?;
    let mut imgs = vec![];
    for i in images {
        imgs.push(load_image(i, &ctx.cwd).await?);
    }
    let prompt = if question.trim().is_empty() {
        "Descreva a imagem em detalhes e de forma objetiva: elementos, textos visíveis (transcreva), cores, layout, pessoas/objetos e qualquer informação útil para quem não pode ver a imagem.".to_string()
    } else {
        format!("{question}\n\nSeja preciso; transcreva textos relevantes visíveis na imagem.")
    };
    let params = crate::llm::GenParams::for_model(&ctx.cfg, &model);
    let r = ep.vision(&model, &prompt, &imgs, &params).await?;
    Ok((
        crate::agent::strip_think(&r.content),
        format!("{model} ({})", ep.name),
    ))
}

#[async_trait]
impl Tool for Vision {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "vision".into(),
            description: "Analisa imagens (arquivos locais, URLs ou capturas do browser) com o modelo de visão configurado e devolve a descrição/resposta em texto. Use para ler prints, fotos, diagramas, gráficos e telas.".into(),
            parameters: json!({"type":"object","properties":{
                "images":{"type":"array","items":{"type":"string"},"description":"Caminhos ou URLs das imagens"},
                "question":{"type":"string","description":"O que você quer saber das imagens (vazio = descrição geral)"}
            },"required":["images"]}),
        }
    }
    fn category(&self) -> Category {
        Category::Read
    }
    async fn run(&self, a: Value, ctx: &ToolCtx) -> Result<String> {
        let images: Vec<String> = match &a["images"] {
            Value::Array(v) => v
                .iter()
                .filter_map(|x| x.as_str().map(String::from))
                .collect(),
            Value::String(s) => vec![s.clone()],
            _ => vec![],
        };
        if images.is_empty() {
            bail!("informe ao menos uma imagem");
        }
        let (text, by) = describe(ctx, &images, a["question"].as_str().unwrap_or("")).await?;
        Ok(format!("[análise feita por {by}]\n{text}"))
    }
}
