//! Cliente para servidores compatíveis com a API OpenAI (LM Studio, Ollama, llama.cpp, vLLM, peers do IAM Link)
//! e roteador que agrega modelos de todos os endpoints.

use crate::config::Config;
use crate::types::{FunctionCall, Message, ToolCall};
use anyhow::{anyhow, bail, Result};
use futures::StreamExt;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct Endpoint {
    pub name: String,
    pub base_url: String,
    pub api_key: Option<String>,
    pub kind: String,
    /// Some(nome) quando é um dispositivo remoto do IAM Link
    pub device: Option<String>,
}

/// Parâmetros de geração (vindos do config + preset do modelo).
#[derive(Debug, Clone, Default)]
pub struct GenParams {
    pub temperature: Option<f32>,
    pub top_p: Option<f32>,
    pub top_k: Option<u32>,
    pub min_p: Option<f32>,
    pub repeat_penalty: Option<f32>,
    pub max_tokens: Option<u32>,
    pub seed: Option<i64>,
    pub draft_model: Option<String>,
    pub presence_penalty: Option<f32>,
    pub frequency_penalty: Option<f32>,
    /// on | off (envia chat_template_kwargs.enable_thinking; só para servidores locais)
    pub reasoning: Option<String>,
    pub json_schema: Option<Value>,
    /// servidor local (llama-server, LM Studio, Ollama, IAM Link): aceita parâmetros fora do padrão OpenAI
    pub local: bool,
    pub extra: serde_json::Map<String, Value>,
}

impl GenParams {
    pub fn for_model(cfg: &Config, model: &str) -> Self {
        let p = cfg.preset_for(model);
        Self {
            temperature: Some(p.temperature.unwrap_or(cfg.temperature)),
            top_p: p.top_p,
            top_k: p.top_k,
            min_p: p.min_p,
            repeat_penalty: p.repeat_penalty,
            // limite padrão evita que modelos locais fiquem gerando sem parar
            max_tokens: p.max_tokens.or(Some(8192)),
            seed: p.seed,
            draft_model: p.draft_model.filter(|d| !d.starts_with("gguf:")),
            presence_penalty: p.presence_penalty,
            frequency_penalty: p.frequency_penalty,
            reasoning: p.reasoning.filter(|r| r == "on" || r == "off"),
            json_schema: p
                .json_schema
                .filter(|s| !s.trim().is_empty())
                .and_then(|s| serde_json::from_str(&s).ok()),
            local: false,
            extra: p
                .extra_body
                .and_then(|t| serde_json::to_value(t).ok())
                .and_then(|v| v.as_object().cloned())
                .unwrap_or_default(),
        }
    }
    /// Como `for_model`, mas aplica os padrões do provider (ex.: presence_penalty 1.0 do Gauss8D).
    pub fn for_model_with_provider(cfg: &Config, model: &str, provider: &str) -> Self {
        let mut p = Self::for_model(cfg, model);
        if let Some(pen) = cfg.presence_penalty_for(model, provider) {
            p.presence_penalty = Some(pen);
        }
        p
    }
    pub fn simple(t: f32) -> Self {
        Self {
            temperature: Some(t),
            ..Default::default()
        }
    }
    fn apply(&self, body: &mut Value, kind: &str) {
        let set = |b: &mut Value, k: &str, v: Option<Value>| {
            if let Some(v) = v {
                b[k] = v;
            }
        };
        set(body, "temperature", self.temperature.map(|x| json!(x)));
        set(body, "top_p", self.top_p.map(|x| json!(x)));
        set(body, "max_tokens", self.max_tokens.map(|x| json!(x)));
        set(body, "seed", self.seed.map(|x| json!(x)));
        // parâmetros não-OpenAI: só para servidores locais que os aceitam
        if kind != "openai" || self.top_k.is_some() {
            set(body, "top_k", self.top_k.map(|x| json!(x)));
            set(body, "min_p", self.min_p.map(|x| json!(x)));
            set(
                body,
                "repeat_penalty",
                self.repeat_penalty.map(|x| json!(x)),
            );
        }
        if kind == "lmstudio" || kind == "iamlink" {
            set(
                body,
                "draft_model",
                self.draft_model.clone().map(|x| json!(x)),
            );
        }
        set(body, "presence_penalty", self.presence_penalty.map(|x| json!(x)));
        set(body, "frequency_penalty", self.frequency_penalty.map(|x| json!(x)));
        if self.local {
            if let Some(r) = &self.reasoning {
                body["chat_template_kwargs"] = json!({"enable_thinking": r == "on"});
            }
        }
        if let Some(s) = &self.json_schema {
            body["response_format"] =
                json!({"type": "json_schema", "json_schema": {"name": "resposta", "schema": s, "strict": true}});
        }
        for (k, v) in &self.extra {
            body[k] = v.clone();
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ModelInfo {
    pub id: String,
    pub provider: String,
    pub device: String,
    pub remote: bool,
    pub loaded: Option<bool>,
    pub kind: Option<String>,
    pub context: Option<u64>,
    pub size: Option<u64>,
    pub quant: Option<String>,
    pub vision: Option<bool>,
    pub tools: Option<bool>,
}

#[derive(Debug, Default, Clone)]
pub struct ChatResponse {
    pub content: String,
    pub reasoning: String,
    pub tool_calls: Vec<ToolCall>,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub finish_reason: Option<String>,
    pub seconds: f64,
    pub ttft: f64,
    pub tokens_per_sec: f64,
    pub draft_accepted: Option<u64>,
    pub draft_total: Option<u64>,
    /// tempo lendo o prompt (llama-server), ms
    pub prompt_ms: f64,
    pub prompt_per_sec: f64,
    /// tokens do prompt reaproveitados do cache do servidor
    pub cached_tokens: u64,
}

pub enum Delta<'a> {
    Text(&'a str),
    Reasoning(&'a str),
    /// argumentos de ferramenta chegando (quantidade de caracteres)
    ToolArgs(usize),
    /// llama-server lendo o prompt: (processados, total, em cache)
    Prompt(u64, u64, u64),
}

fn http() -> reqwest::Client {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .build()
        .expect("http client")
}

impl Endpoint {
    fn root(&self) -> String {
        self.base_url
            .trim_end_matches('/')
            .trim_end_matches("/v1")
            .to_string()
    }

    pub fn is_local(&self) -> bool {
        if self.name == "gguf" {
            return true;
        }
        let u = self.base_url.to_lowercase();
        u.contains("localhost")
            || u.contains("127.0.0.1")
            || u.contains("[::1]")
            || self.device.is_some()
    }

    fn auth(&self, rb: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        match &self.api_key {
            Some(k) if !k.is_empty() => rb.bearer_auth(k),
            _ => rb,
        }
    }

    /// Consulta `/health` de um servidor local (usado pelo invram-run do Gauss8D).
    pub async fn health(&self) -> Result<Value> {
        let r = self
            .auth(http().get(format!("{}/health", self.root())))
            .timeout(Duration::from_secs(2))
            .send()
            .await?;
        if !r.status().is_success() {
            bail!("{}: HTTP {}", self.name, r.status());
        }
        Ok(r.json().await?)
    }

    /// Pede ao invram-run para colocar o Gauss8D em park (descarrega a GPU).
    pub async fn park_invram(&self) -> Result<Value> {
        let r = self
            .auth(http().post(format!("{}/v1/invram/park", self.root())))
            .timeout(Duration::from_secs(8))
            .send()
            .await?;
        if !r.status().is_success() {
            bail!("{}: HTTP {}", self.name, r.status());
        }
        Ok(r.json().await?)
    }

    pub async fn list_models(&self) -> Result<Vec<ModelInfo>> {
        let c = http();
        let device = self.device.clone().unwrap_or_else(|| "local".into());
        // LM Studio: API REST nativa traz estado (carregado/não carregado) e contexto.
        // Modelos de outras máquinas do LM Link também aparecem aqui.
        if self.kind == "lmstudio" {
            if let Ok(r) = self
                .auth(c.get(format!("{}/api/v1/models", self.root())))
                .timeout(Duration::from_secs(5))
                .send()
                .await
            {
                if r.status().is_success() {
                    if let Ok(v) = r.json::<Value>().await {
                        if let Some(ms) = v["models"].as_array() {
                            return Ok(ms
                                .iter()
                                .map(|m| ModelInfo {
                                    id: m["key"].as_str().unwrap_or_default().to_string(),
                                    provider: self.name.clone(),
                                    device: device.clone(),
                                    remote: self.device.is_some(),
                                    loaded: Some(
                                        m["loaded_instances"]
                                            .as_array()
                                            .map(|a| !a.is_empty())
                                            .unwrap_or(false),
                                    ),
                                    kind: m["type"].as_str().map(String::from),
                                    context: m["max_context_length"].as_u64(),
                                    size: m["size_bytes"].as_u64(),
                                    quant: m["quantization"]["name"].as_str().map(String::from),
                                    vision: m["capabilities"]["vision"].as_bool(),
                                    tools: m["capabilities"]["trained_for_tool_use"].as_bool(),
                                })
                                .collect());
                        }
                    }
                }
            }
            if let Ok(r) = self
                .auth(c.get(format!("{}/api/v0/models", self.root())))
                .timeout(Duration::from_secs(5))
                .send()
                .await
            {
                if r.status().is_success() {
                    let v: Value = r.json().await?;
                    let mut out = vec![];
                    for m in v["data"].as_array().cloned().unwrap_or_default() {
                        out.push(ModelInfo {
                            id: m["id"].as_str().unwrap_or_default().to_string(),
                            provider: self.name.clone(),
                            device: device.clone(),
                            remote: self.device.is_some(),
                            loaded: m["state"].as_str().map(|s| s == "loaded"),
                            kind: m["type"].as_str().map(String::from),
                            context: m["max_context_length"].as_u64(),
                            size: None,
                            quant: m["quantization"].as_str().map(String::from),
                            vision: None,
                            tools: None,
                        });
                    }
                    return Ok(out);
                }
            }
        }
        if self.kind == "anthropic" {
            return crate::anthropic::list_models(self).await;
        }
        let r = self
            .auth(c.get(format!("{}/models", self.base_url.trim_end_matches('/'))))
            .timeout(Duration::from_secs(5))
            .send()
            .await?;
        if !r.status().is_success() {
            bail!("{}: HTTP {}", self.name, r.status());
        }
        let v: Value = r.json().await?;
        Ok(v["data"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(|m| ModelInfo {
                id: m["id"].as_str().unwrap_or_default().to_string(),
                provider: m["provider"]
                    .as_str()
                    .map(String::from)
                    .unwrap_or_else(|| self.name.clone()),
                device: m["device"]
                    .as_str()
                    .map(String::from)
                    .unwrap_or_else(|| device.clone()),
                remote: self.device.is_some(),
                loaded: m["loaded"].as_bool(),
                kind: m["type"].as_str().map(String::from),
                context: m["context"].as_u64(),
                size: m["size"].as_u64(),
                quant: None,
                vision: m["vision"].as_bool(),
                tools: None,
            })
            .collect())
    }

    /// Chamada de chat com streaming SSE. `on_delta` recebe texto e raciocínio conforme chegam.
    pub async fn chat(
        &self,
        model: &str,
        messages: &[Message],
        tools: &[Value],
        params: &GenParams,
        mut on_delta: impl FnMut(Delta),
    ) -> Result<ChatResponse> {
        if self.kind == "anthropic" {
            return crate::anthropic::chat(self, model, messages, tools, params, on_delta).await;
        }
        let t0 = std::time::Instant::now();
        let mut body = json!({
            "model": model,
            "messages": messages,
            "stream": true,
            "stream_options": {"include_usage": true},
        });
        params.apply(&mut body, &self.kind);
        if !tools.is_empty() {
            body["tools"] = Value::Array(tools.to_vec());
            body["tool_choice"] = json!("auto");
        }
        // llama-server do IAM: manda o progresso da leitura do prompt (prompt_progress)
        if self.name == "gguf" {
            body["return_progress"] = json!(true);
        }
        let url = format!("{}/chat/completions", self.base_url.trim_end_matches('/'));
        let resp = self
            .auth(http().post(&url).json(&body))
            .send()
            .await
            .map_err(|e| anyhow!("{}: {e}", self.name))?;
        if !resp.status().is_success() {
            let st = resp.status();
            let t = resp.text().await.unwrap_or_default();
            bail!(
                "{} respondeu HTTP {st}: {}",
                self.name,
                crate::types::truncate(&t, 800)
            );
        }
        let mut out = ChatResponse::default();
        // acumula tool calls por índice
        let mut calls: BTreeMap<u64, (String, String, String)> = BTreeMap::new();
        let mut stream = resp.bytes_stream();
        let mut buf = String::new();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk?;
            buf.push_str(&String::from_utf8_lossy(&chunk));
            while let Some(pos) = buf.find('\n') {
                let line = buf[..pos].trim().to_string();
                buf.drain(..=pos);
                let Some(data) = line.strip_prefix("data:") else {
                    continue;
                };
                let data = data.trim();
                if data == "[DONE]" {
                    continue;
                }
                let Ok(v) = serde_json::from_str::<Value>(data) else {
                    continue;
                };
                // LM Studio: estatísticas de geração e speculative decoding
                if let Some(st) = v.get("stats").filter(|u| u.is_object()) {
                    out.tokens_per_sec = st["tokens_per_second"]
                        .as_f64()
                        .unwrap_or(out.tokens_per_sec);
                    out.draft_accepted = st["accepted_draft_tokens_count"]
                        .as_u64()
                        .or(out.draft_accepted);
                    out.draft_total = st["total_draft_tokens_count"].as_u64().or(out.draft_total);
                }
                if let Some(pp) = v.get("prompt_progress").filter(|u| u.is_object()) {
                    on_delta(Delta::Prompt(
                        pp["processed"].as_u64().unwrap_or(0),
                        pp["total"].as_u64().unwrap_or(0),
                        pp["cache"].as_u64().unwrap_or(0),
                    ));
                }
                // llama-server: timings
                if let Some(t) = v.get("timings").filter(|u| u.is_object()) {
                    out.prompt_ms = t["prompt_ms"].as_f64().unwrap_or(out.prompt_ms);
                    out.prompt_per_sec = t["prompt_per_second"].as_f64().unwrap_or(out.prompt_per_sec);
                    out.cached_tokens = t["cache_n"].as_u64().unwrap_or(out.cached_tokens);
                    out.tokens_per_sec = t["predicted_per_second"]
                        .as_f64()
                        .unwrap_or(out.tokens_per_sec);
                    out.draft_accepted = t["draft_n_accepted"].as_u64().or(out.draft_accepted);
                    out.draft_total = t["draft_n"].as_u64().or(out.draft_total);
                }
                if let Some(u) = v.get("usage").filter(|u| !u.is_null()) {
                    if let Some(c) = u["prompt_tokens_details"]["cached_tokens"].as_u64() {
                        out.cached_tokens = out.cached_tokens.max(c);
                    }
                    out.prompt_tokens = u["prompt_tokens"].as_u64().unwrap_or(0);
                    out.completion_tokens = u["completion_tokens"].as_u64().unwrap_or(0);
                }
                let Some(choice) = v["choices"].get(0) else {
                    continue;
                };
                if let Some(fr) = choice["finish_reason"].as_str() {
                    out.finish_reason = Some(fr.to_string());
                }
                let d = &choice["delta"];
                if out.ttft == 0.0
                    && (d["content"]
                        .as_str()
                        .map(|x| !x.is_empty())
                        .unwrap_or(false)
                        || d.get("tool_calls").is_some()
                        || d.get("reasoning_content").is_some())
                {
                    out.ttft = t0.elapsed().as_secs_f64();
                }
                if let Some(t) = d["content"].as_str() {
                    if !t.is_empty() {
                        out.content.push_str(t);
                        on_delta(Delta::Text(t));
                    }
                }
                for key in ["reasoning_content", "reasoning"] {
                    if let Some(t) = d[key].as_str() {
                        if !t.is_empty() {
                            out.reasoning.push_str(t);
                            on_delta(Delta::Reasoning(t));
                        }
                    }
                }
                if let Some(tcs) = d["tool_calls"].as_array() {
                    for (n, tc) in tcs.iter().enumerate() {
                        let idx = tc["index"].as_u64().unwrap_or(n as u64);
                        let e = calls.entry(idx).or_default();
                        if let Some(id) = tc["id"].as_str() {
                            if !id.is_empty() {
                                e.0 = id.to_string();
                            }
                        }
                        if let Some(nm) = tc["function"]["name"].as_str() {
                            e.1.push_str(nm);
                        }
                        if let Some(a) = tc["function"]["arguments"].as_str() {
                            e.2.push_str(a);
                            on_delta(Delta::ToolArgs(a.len()));
                        } else if tc["function"]["arguments"].is_object() {
                            e.2.push_str(&tc["function"]["arguments"].to_string());
                        }
                    }
                }
            }
        }
        out.seconds = t0.elapsed().as_secs_f64();
        if out.completion_tokens == 0 {
            out.completion_tokens = ((out.content.len() + out.reasoning.len()) / 4) as u64;
        }
        if out.tokens_per_sec == 0.0 {
            out.tokens_per_sec = out.completion_tokens as f64 / (out.seconds - out.ttft).max(0.001);
        }
        for (i, (id, name, args)) in calls {
            out.tool_calls.push(ToolCall {
                id: if id.is_empty() {
                    format!("call_{}_{}", i, uuid::Uuid::new_v4().simple())
                } else {
                    id
                },
                kind: "function".into(),
                function: FunctionCall {
                    name,
                    arguments: if args.trim().is_empty() {
                        "{}".into()
                    } else {
                        args
                    },
                },
            });
        }
        Ok(out)
    }
}

impl Endpoint {
    /// Envia imagens (mime, base64) + pergunta a um modelo com visão e devolve a resposta em texto.
    pub async fn vision(
        &self,
        model: &str,
        prompt: &str,
        images: &[(String, String)],
        params: &GenParams,
    ) -> Result<ChatResponse> {
        let t0 = std::time::Instant::now();
        let mut out = ChatResponse::default();
        if self.kind == "anthropic" {
            let mut content: Vec<Value> = images
                .iter()
                .map(|(mime, b64)| json!({"type": "image", "source": {"type": "base64", "media_type": mime, "data": b64}}))
                .collect();
            content.push(json!({"type": "text", "text": prompt}));
            let body = json!({"model": model, "max_tokens": params.max_tokens.unwrap_or(4096), "messages": [{"role": "user", "content": content}]});
            let r = http()
                .post(format!("{}/messages", self.base_url.trim_end_matches('/')))
                .header("x-api-key", self.api_key.clone().unwrap_or_default())
                .header("anthropic-version", "2023-06-01")
                .json(&body)
                .send()
                .await?;
            let st = r.status();
            let v: Value = r.json().await?;
            if !st.is_success() {
                bail!(
                    "visão ({}): HTTP {st}: {}",
                    self.name,
                    v["error"]["message"]
                );
            }
            out.content = v["content"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|b| b["text"].as_str())
                        .collect::<Vec<_>>()
                        .join("")
                })
                .unwrap_or_default();
            out.prompt_tokens = v["usage"]["input_tokens"].as_u64().unwrap_or(0);
            out.completion_tokens = v["usage"]["output_tokens"].as_u64().unwrap_or(0);
        } else {
            let mut content: Vec<Value> = vec![json!({"type": "text", "text": prompt})];
            for (mime, b64) in images {
                content.push(json!({"type": "image_url", "image_url": {"url": format!("data:{mime};base64,{b64}")}}));
            }
            let mut body = json!({"model": model, "stream": false, "messages": [{"role": "user", "content": content}]});
            params.apply(&mut body, &self.kind);
            let r = self
                .auth(
                    http()
                        .post(format!(
                            "{}/chat/completions",
                            self.base_url.trim_end_matches('/')
                        ))
                        .json(&body),
                )
                .send()
                .await?;
            let st = r.status();
            let txt = r.text().await?;
            if !st.is_success() {
                bail!(
                    "visão ({}): HTTP {st}: {}",
                    self.name,
                    crate::types::truncate(&txt, 600)
                );
            }
            let v: Value = serde_json::from_str(&txt)?;
            let m = &v["choices"][0]["message"];
            out.content = m["content"].as_str().unwrap_or("").to_string();
            out.reasoning = m["reasoning_content"].as_str().unwrap_or("").to_string();
            out.prompt_tokens = v["usage"]["prompt_tokens"].as_u64().unwrap_or(0);
            out.completion_tokens = v["usage"]["completion_tokens"].as_u64().unwrap_or(0);
        }
        out.seconds = t0.elapsed().as_secs_f64();
        out.tokens_per_sec = out.completion_tokens as f64 / out.seconds.max(0.001);
        crate::logging::log(
            "vision",
            json!({"model": model, "provider": self.name, "images": images.len(), "prompt_tokens": out.prompt_tokens, "completion_tokens": out.completion_tokens, "seconds": out.seconds}),
        );
        Ok(out)
    }
}

/// Agrega provedores locais + peers do IAM Link.
#[derive(Clone)]
pub struct Router {
    pub endpoints: Vec<Endpoint>,
    pub default_provider: String,
    pub preferred_device: Option<String>,
    pub cfg: Config,
    pub gguf: crate::gguf::ServerManager,
}

impl Router {
    pub fn from_config(cfg: &Config) -> Self {
        let mut endpoints = vec![];
        for (name, p) in &cfg.providers {
            if !p.enabled {
                continue;
            }
            let key = crate::config::resolve_key(&p.api_key);
            let local = p.base_url.contains("localhost") || p.base_url.contains("127.0.0.1");
            // provedor na nuvem sem chave configurada fica de fora
            if !local && key.is_none() {
                continue;
            }
            endpoints.push(Endpoint {
                name: name.clone(),
                base_url: p.base_url.clone(),
                api_key: key,
                kind: p.kind.clone(),
                device: None,
            });
        }
        // Gauss8D (invram-run): provider local opcional, exposto via API OpenAI-compatível.
        // Fica desligado por padrão e só entra no roteador quando ativado nas configurações.
        if cfg.gauss8d.enabled {
            endpoints.push(Endpoint {
                name: "gauss8d".into(),
                base_url: cfg.gauss8d.base_url.clone(),
                api_key: crate::config::resolve_key(&Some(cfg.gauss8d.api_key.clone())),
                kind: "openai".into(),
                device: None,
            });
        }
        for peer in &cfg.link.peers {
            if peer.enabled {
                endpoints.push(Endpoint {
                    name: format!("link:{}", peer.name),
                    base_url: format!("{}/v1", peer.url.trim_end_matches('/')),
                    api_key: peer.token.clone(),
                    kind: "iamlink".into(),
                    device: Some(peer.name.clone()),
                });
            }
        }
        Self {
            endpoints,
            default_provider: cfg.default_provider.clone(),
            preferred_device: cfg.link.preferred_device.clone(),
            cfg: cfg.clone(),
            gguf: crate::gguf::ServerManager::default(),
        }
    }

    /// Lista modelos de todos os endpoints em paralelo (endpoints offline são ignorados).
    pub async fn list_all(&self) -> Vec<(String, Result<Vec<ModelInfo>>)> {
        let futs = self
            .endpoints
            .iter()
            .map(|e| async move { (e.name.clone(), e.list_models().await) });
        let mut out = futures::future::join_all(futs).await;
        // GGUFs já carregados no llama-server do IAM contam como modelos disponíveis (modo automático)
        let live = crate::gguf::live_states().await;
        if !live.is_empty() {
            out.push((
                "gguf".into(),
                Ok(live
                    .iter()
                    .map(|st| ModelInfo {
                        id: st.model_id.clone(),
                        provider: "gguf".into(),
                        device: "local".into(),
                        remote: false,
                        loaded: Some(true),
                        kind: Some("llm".into()),
                        context: Some(st.ctx as u64),
                        size: None,
                        quant: None,
                        vision: None,
                        tools: None,
                    })
                    .collect()),
            ));
        }
        out
    }

    /// Resolve "provedor/modelo", "modelo@dispositivo" ou só "modelo".
    pub async fn resolve(&self, spec: &str) -> Result<(Endpoint, String)> {
        // GGUF local: sobe o llama-server automaticamente
        if spec.starts_with("gguf:") || spec.to_lowercase().ends_with(".gguf") {
            let (url, id) = self.gguf.ensure(&self.cfg, spec).await?;
            return Ok((
                Endpoint {
                    name: "gguf".into(),
                    base_url: url,
                    api_key: None,
                    kind: "openai".into(),
                    device: None,
                },
                id,
            ));
        }
        if let Some((prov, model)) = spec.split_once("::") {
            let e = self
                .endpoints
                .iter()
                .find(|e| e.name == prov)
                .ok_or_else(|| anyhow!("provedor '{prov}' não encontrado"))?;
            return Ok((e.clone(), model.to_string()));
        }
        if let Some((model, dev)) = spec.rsplit_once('@') {
            if let Some(e) = self
                .endpoints
                .iter()
                .find(|e| e.device.as_deref() == Some(dev) || e.name == dev)
            {
                return Ok((e.clone(), model.to_string()));
            }
        }
        let all = self.list_all().await;
        let mut found: Vec<(Endpoint, ModelInfo)> = vec![];
        for (name, r) in all {
            if let Ok(models) = r {
                for m in models {
                    if spec.is_empty() || m.id == spec || m.id.ends_with(&format!("/{spec}")) {
                        let ep = self
                            .endpoints
                            .iter()
                            .find(|e| e.name == name)
                            .cloned()
                            .or_else(|| {
                                (name == "gguf").then(|| Endpoint {
                                    name: "gguf".into(),
                                    base_url: String::new(),
                                    api_key: None,
                                    kind: "openai".into(),
                                    device: None,
                                })
                            });
                        if let Some(e) = ep {
                            found.push((e, m));
                        }
                    }
                }
            }
        }
        if found.is_empty() {
            if spec.is_empty() {
                bail!("nenhum modelo disponível. Abra o LM Studio/Ollama e carregue um modelo, ou configure ~/.iam/config.toml");
            }
            // deixa o provedor padrão tentar (ex.: Ollama carrega sob demanda)
            let e = self
                .endpoints
                .iter()
                .find(|e| e.name == self.default_provider)
                .or(self.endpoints.first())
                .ok_or_else(|| anyhow!("nenhum provedor configurado"))?;
            return Ok((e.clone(), spec.to_string()));
        }
        // modo automático nunca escolhe sozinho um modelo pago (a menos que o provedor padrão seja ele)
        if spec.is_empty() {
            let default_is_cloud = self
                .endpoints
                .iter()
                .any(|e| e.name == self.default_provider && !e.is_local());
            if !default_is_cloud {
                found.retain(|(e, m)| {
                    e.is_local()
                        && m.kind.as_deref() != Some("embeddings")
                        && !m.id.contains("embed")
                });
                if found.is_empty() {
                    bail!("nenhum modelo local carregado. Carregue um (aba Modelos, `iam models load …` ou abra o LM Studio/Ollama) ou escolha um modelo específico");
                }
            }
        }
        // ordem de preferência: modelo já carregado > dispositivo preferido > local > provedor padrão
        found.sort_by_key(|(e, m)| {
            let loaded = if m.loaded == Some(true) { 0 } else { 1 };
            let pref = match (&self.preferred_device, &e.device) {
                (Some(p), Some(d)) if p == d => 0,
                _ => 1,
            };
            let local = if e.is_local() && e.device.is_none() {
                0
            } else if e.is_local() {
                1
            } else {
                2
            };
            let def = if e.name == self.default_provider {
                0
            } else {
                1
            };
            let llm = if m.kind.as_deref() == Some("embeddings") || m.id.contains("embed") {
                1
            } else {
                0
            };
            (
                llm,
                local.min(if def == 0 { 0 } else { 2 }),
                loaded,
                pref,
                local,
                def,
            )
        });
        let (e, m) = found.remove(0);
        if m.provider == "gguf" {
            let (url, id) = self.gguf.ensure(&self.cfg, &m.id).await?;
            return Ok((
                Endpoint {
                    name: "gguf".into(),
                    base_url: url,
                    api_key: None,
                    kind: "openai".into(),
                    device: None,
                },
                id,
            ));
        }
        Ok((e, m.id))
    }
}
