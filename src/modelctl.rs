//! Carregar/descarregar modelos na memória e ver o que está carregado (LM Studio, Ollama, llama-server).

use crate::config::Config;
use crate::hub::{lmstudio_root, ollama_root};
use anyhow::{bail, Result};
use serde::Serialize;
use serde_json::{json, Value};
use std::time::Duration;

#[derive(Debug, Clone, Serialize)]
pub struct Loaded {
    pub backend: String,
    pub model: String,
    pub context: Option<u64>,
    pub size_mb: Option<u64>,
    pub vram_mb: Option<u64>,
    pub detail: String,
}

fn c() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(600))
        .build()
        .unwrap()
}

fn lms_key(cfg: &Config) -> Option<String> {
    cfg.providers
        .get("lmstudio")
        .and_then(|p| crate::config::resolve_key(&p.api_key))
        .or_else(|| std::env::var("LM_API_TOKEN").ok())
}

/// Lista modelos carregados em todos os backends locais.
pub async fn ps(cfg: &Config) -> Vec<Loaded> {
    let mut out = vec![];
    // LM Studio v1
    let mut rb = c()
        .get(format!("{}/api/v1/models", lmstudio_root(cfg)))
        .timeout(Duration::from_secs(4));
    if let Some(k) = lms_key(cfg) {
        rb = rb.bearer_auth(k);
    }
    if let Ok(r) = rb.send().await {
        if let Ok(v) = r.json::<Value>().await {
            for m in v["models"].as_array().cloned().unwrap_or_default() {
                for inst in m["loaded_instances"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
                {
                    let cf = &inst["config"];
                    out.push(Loaded {
                        backend: "lmstudio".into(),
                        model: inst["id"].as_str().unwrap_or("").into(),
                        context: cf["context_length"].as_u64(),
                        size_mb: m["size_bytes"].as_u64().map(|b| b / 1_048_576),
                        vram_mb: None,
                        detail: format!(
                            "{} · flash_attn {} · kv na GPU {}",
                            m["quantization"]["name"].as_str().unwrap_or(""),
                            cf["flash_attention"],
                            cf["offload_kv_cache_to_gpu"]
                        ),
                    });
                }
            }
        }
    }
    // Ollama
    if let Ok(r) = c()
        .get(format!("{}/api/ps", ollama_root(cfg)))
        .timeout(Duration::from_secs(4))
        .send()
        .await
    {
        if let Ok(v) = r.json::<Value>().await {
            for m in v["models"].as_array().cloned().unwrap_or_default() {
                out.push(Loaded {
                    backend: "ollama".into(),
                    model: m["name"].as_str().unwrap_or("").into(),
                    context: m["context_length"].as_u64(),
                    size_mb: m["size"].as_u64().map(|b| b / 1_048_576),
                    vram_mb: m["size_vram"].as_u64().map(|b| b / 1_048_576),
                    detail: format!(
                        "expira {}",
                        m["expires_at"]
                            .as_str()
                            .unwrap_or("")
                            .get(11..19)
                            .unwrap_or("")
                    ),
                });
            }
        }
    }
    // llama-server do IAM
    for st in crate::gguf::live_states().await {
        out.push(Loaded {
            backend: "llama-server".into(),
            model: st.model_id,
            context: Some(st.ctx as u64),
            size_mb: Some(st.est_mb).filter(|x| *x > 0),
            vram_mb: None,
            detail: format!(
                "pid {} · porta {}{}",
                st.pid,
                st.port,
                st.draft
                    .map(|d| format!(" · draft {d}"))
                    .unwrap_or_default()
            ),
        });
    }
    out
}

/// Carrega: "lmstudio::chave", "ollama::nome", "gguf:nome" (o backend é deduzido pelo prefixo).
pub async fn load(cfg: &Config, spec: &str, ctx: Option<usize>) -> Result<String> {
    load_with(cfg, spec, ctx, None).await
}

/// "auto" → -1, "all"/"todas"/"gpu" → 999 (ou -1 para cpu_moe: todos), "cpu"/"ram" → 0, número → número.
pub fn parse_layers(s: &str) -> Result<i32> {
    Ok(match s.trim().to_lowercase().as_str() {
        "auto" | "automatico" | "automático" => -1,
        "all" | "todas" | "todos" | "gpu" | "tudo" => 999,
        "cpu" | "ram" | "none" | "nenhum" | "nenhuma" => 0,
        n => n
            .parse()
            .map_err(|_| anyhow::anyhow!("valor inválido '{s}': use auto, all, cpu ou um número"))?,
    })
}

/// Experts de MoE na RAM: "all"/"todos" → -1, "0"/"none"/"auto" → 0 (nenhum fixo), número → número.
pub fn parse_moe(s: &str) -> Result<i32> {
    Ok(match s.trim().to_lowercase().as_str() {
        "all" | "todos" | "todas" | "tudo" | "ram" | "cpu" => -1,
        "auto" | "none" | "nenhum" | "0" => 0,
        n => n
            .parse()
            .map_err(|_| anyhow::anyhow!("valor inválido '{s}': use all, 0 ou um número de camadas"))?,
    })
}

/// Divisão GPU/RAM escolhida pelo usuário. None = mantém o que está no preset.
#[derive(Debug, Clone, Default)]
pub struct Offload {
    /// -1 automático, 0 só RAM, N camadas, 999 todas
    pub gpu_layers: Option<i32>,
    /// camadas com experts de MoE na RAM; -1 = todas; 0 = nenhuma
    pub cpu_moe: Option<i32>,
    pub vram_margin_mb: Option<u32>,
    /// visão própria do modelo: Some(Some(true)) liga, Some(Some(false)) desliga, Some(None) automático
    pub vision: Option<Option<bool>>,
}

/// "on"/"ligada" → Some(true), "off"/"desligada" → Some(false), "auto" → None
pub fn parse_vision(s: &str) -> Result<Option<bool>> {
    Ok(match s.trim().to_lowercase().as_str() {
        "on" | "sim" | "true" | "ligada" | "ligar" | "1" => Some(true),
        "off" | "nao" | "não" | "false" | "desligada" | "desligar" | "0" => Some(false),
        "auto" | "automatico" | "automático" => None,
        _ => bail!("valor inválido '{s}': use on, off ou auto"),
    })
}

impl Offload {
    pub fn is_empty(&self) -> bool {
        self.gpu_layers.is_none()
            && self.cpu_moe.is_none()
            && self.vram_margin_mb.is_none()
            && self.vision.is_none()
    }
    /// Grava a escolha no preset do modelo sem carregar.
    pub fn save_for(&self, cfg: &Config, spec: &str) -> Result<String> {
        let id = if spec.starts_with("gguf:") || spec.ends_with(".gguf") {
            crate::gguf::find(cfg, spec)?.id
        } else {
            spec.to_string()
        };
        let mut disk = Config::load_global()?;
        disk.update_preset_for(&id, |p| self.apply(p));
        disk.save()?;
        Ok(id)
    }
    fn apply(&self, p: &mut crate::config::ModelPreset) {
        if let Some(g) = self.gpu_layers {
            p.gpu_layers = Some(g);
            if g < 0 {
                p.cpu_moe = None; // automático decide os experts também
            }
        }
        if let Some(c) = self.cpu_moe {
            p.cpu_moe = if c == 0 { None } else { Some(c) };
        }
        if let Some(m) = self.vram_margin_mb {
            p.vram_margin_mb = Some(m);
        }
        if let Some(v) = self.vision {
            p.vision = v;
        }
    }
}

/// Carrega um GGUF com a divisão GPU/RAM indicada e grava a escolha no preset do modelo,
/// para que os próximos carregamentos (inclusive os automáticos do chat) usem a mesma divisão.
pub async fn load_offload(
    cfg: &Config,
    spec: &str,
    ctx: Option<usize>,
    off: &Offload,
    progress: Option<crate::gguf::ProgressFn>,
) -> Result<String> {
    let mut cfg2 = cfg.clone();
    if !off.is_empty() {
        let id = if spec.starts_with("gguf:") || spec.ends_with(".gguf") {
            crate::gguf::find(cfg, spec)?.id
        } else {
            spec.to_string()
        };
        let mut disk = Config::load_global()?;
        disk.update_preset_for(&id, |p| off.apply(p));
        disk.save()?;
        cfg2.update_preset_for(&id, |p| off.apply(p));
    }
    load_with(&cfg2, spec, ctx, progress).await
}

pub async fn load_with(
    cfg: &Config,
    spec: &str,
    ctx: Option<usize>,
    progress: Option<crate::gguf::ProgressFn>,
) -> Result<String> {
    let t0 = std::time::Instant::now();
    if spec.starts_with("gguf:") || spec.ends_with(".gguf") {
        let m = crate::gguf::find(cfg, spec)?;
        let mut cfg2 = cfg.clone();
        if let Some(c) = ctx {
            cfg2.models.gguf_ctx = c;
            cfg2.model_presets
                .iter_mut()
                .for_each(|p| p.context_length = None);
        }
        let st = crate::gguf::ServerManager::default()
            .load(&cfg2, &m, progress)
            .await?;
        return Ok(format!(
            "{} carregado no llama-server (ctx {}, porta {}) em {:.1}s",
            st.model_id,
            st.ctx,
            st.port,
            t0.elapsed().as_secs_f64()
        ));
    }
    let (backend, model) = spec.split_once("::").unwrap_or(("lmstudio", spec));
    let preset = cfg.preset_for(model);
    let ctx = ctx.or(preset.context_length);
    match backend {
        "lmstudio" => {
            let mut body = json!({"model": model, "echo_load_config": true});
            if let Some(c) = ctx {
                body["context_length"] = json!(c);
            }
            if let Some(fa) = preset.flash_attention {
                body["flash_attention"] = json!(fa);
            }
            let mut rb = c()
                .post(format!("{}/api/v1/models/load", lmstudio_root(cfg)))
                .json(&body);
            if let Some(k) = lms_key(cfg) {
                rb = rb.bearer_auth(k);
            }
            let r = rb.send().await?;
            let st = r.status();
            let v: Value = r.json().await.unwrap_or_default();
            if !st.is_success() {
                bail!(
                    "LM Studio load HTTP {st}: {}",
                    v["error"]
                        .as_str()
                        .map(String::from)
                        .unwrap_or(v.to_string())
                );
            }
            crate::logging::log(
                "load",
                json!({"backend": "lmstudio", "model": model, "response": v}),
            );
            Ok(format!(
                "{} carregado no LM Studio em {:.1}s · config {}",
                v["instance_id"].as_str().unwrap_or(model),
                v["load_time_seconds"].as_f64().unwrap_or(0.0),
                v["load_config"]
            ))
        }
        "ollama" => {
            let mut body = json!({"model": model, "keep_alive": "30m", "prompt": ""});
            if let Some(c) = ctx {
                body["options"] = json!({"num_ctx": c});
            }
            let r = c()
                .post(format!("{}/api/generate", ollama_root(cfg)))
                .json(&body)
                .send()
                .await?;
            if !r.status().is_success() {
                bail!(
                    "Ollama HTTP {}: {}",
                    r.status(),
                    r.text().await.unwrap_or_default()
                );
            }
            crate::logging::log(
                "load",
                json!({"backend": "ollama", "model": model, "ctx": ctx}),
            );
            Ok(format!(
                "{model} carregado no Ollama (fica 30 min na memória) em {:.1}s",
                t0.elapsed().as_secs_f64()
            ))
        }
        other => {
            bail!("backend '{other}' não suporta carregamento; use lmstudio::, ollama:: ou gguf:")
        }
    }
}

pub async fn unload(cfg: &Config, spec: &str) -> Result<String> {
    if spec == "all" || spec == "tudo" {
        let mut msgs = vec![];
        for l in ps(cfg).await {
            let s = match l.backend.as_str() {
                "llama-server" => l.model.clone(),
                b => format!("{b}::{}", l.model),
            };
            msgs.push(
                Box::pin(unload(cfg, &s))
                    .await
                    .unwrap_or_else(|e| e.to_string()),
            );
        }
        return Ok(if msgs.is_empty() {
            "nada carregado".into()
        } else {
            msgs.join("\n")
        });
    }
    if spec.starts_with("gguf:") || spec == "llama-server" {
        let which = if spec == "llama-server" {
            None
        } else {
            Some(spec)
        };
        let v = crate::gguf::stop_server(which);
        return Ok(if v.is_empty() {
            "nenhum llama-server correspondente rodando".into()
        } else {
            v.iter()
                .map(|s| format!("{} descarregado", s.model_id))
                .collect::<Vec<_>>()
                .join("\n")
        });
    }
    let (backend, model) = spec.split_once("::").unwrap_or(("lmstudio", spec));
    match backend {
        "lmstudio" => {
            let mut rb = c()
                .post(format!("{}/api/v1/models/unload", lmstudio_root(cfg)))
                .json(&json!({"instance_id": model}));
            if let Some(k) = lms_key(cfg) {
                rb = rb.bearer_auth(k);
            }
            let r = rb.send().await?;
            if !r.status().is_success() {
                bail!(
                    "LM Studio unload HTTP {}: {}",
                    r.status(),
                    r.text().await.unwrap_or_default()
                );
            }
        }
        "ollama" => {
            c().post(format!("{}/api/generate", ollama_root(cfg)))
                .json(&json!({"model": model, "keep_alive": 0}))
                .send()
                .await?;
        }
        other => bail!("backend '{other}' desconhecido"),
    }
    crate::logging::log("unload", json!({"backend": backend, "model": model}));
    Ok(format!("{model} descarregado do {backend}"))
}
