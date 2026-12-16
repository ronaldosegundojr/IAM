//! Adaptador nativo para a API Messages da Anthropic (Claude), com streaming e tool use.
//! Converte do formato OpenAI usado internamente pelo IAM.

use crate::llm::{ChatResponse, Delta, Endpoint, GenParams, ModelInfo};
use crate::types::{FunctionCall, Message, Role, ToolCall};
use anyhow::{bail, Result};
use futures::StreamExt;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::time::Duration;

const VERSION: &str = "2023-06-01";

fn req(e: &Endpoint, rb: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
    rb.header("x-api-key", e.api_key.clone().unwrap_or_default())
        .header("anthropic-version", VERSION)
}

pub async fn list_models(e: &Endpoint) -> Result<Vec<ModelInfo>> {
    let r = req(
        e,
        reqwest::Client::new().get(format!("{}/models", e.base_url.trim_end_matches('/'))),
    )
    .timeout(Duration::from_secs(8))
    .send()
    .await?;
    if !r.status().is_success() {
        bail!("anthropic: HTTP {}", r.status());
    }
    let v: Value = r.json().await?;
    Ok(v["data"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|m| ModelInfo {
            id: m["id"].as_str().unwrap_or_default().into(),
            provider: e.name.clone(),
            device: "nuvem".into(),
            remote: true,
            loaded: Some(true),
            kind: Some("llm".into()),
            context: None,
            size: None,
            quant: None,
            vision: Some(true),
            tools: Some(true),
        })
        .collect())
}

/// Converte mensagens OpenAI → (system, messages Anthropic).
pub fn convert(messages: &[Message]) -> (String, Vec<Value>) {
    let mut system = String::new();
    let mut out: Vec<Value> = vec![];
    for m in messages {
        match m.role {
            Role::System => {
                if !system.is_empty() {
                    system.push_str("\n\n");
                }
                system.push_str(m.text());
            }
            Role::User => {
                out.push(json!({"role": "user", "content": [{"type": "text", "text": m.text()}]}))
            }
            Role::Assistant => {
                let mut blocks = vec![];
                if !m.text().is_empty() {
                    blocks.push(json!({"type": "text", "text": m.text()}));
                }
                for c in m.tool_calls.iter().flatten() {
                    let input: Value =
                        serde_json::from_str(&c.function.arguments).unwrap_or(json!({}));
                    blocks.push(json!({"type": "tool_use", "id": c.id, "name": c.function.name, "input": input}));
                }
                if blocks.is_empty() {
                    blocks.push(json!({"type": "text", "text": "…"}));
                }
                out.push(json!({"role": "assistant", "content": blocks}));
            }
            Role::Tool => {
                let block = json!({"type": "tool_result", "tool_use_id": m.tool_call_id, "content": m.text()});
                // resultados consecutivos vão na mesma mensagem de usuário
                if let Some(last) = out.last_mut() {
                    if last["role"] == "user"
                        && last["content"]
                            .as_array()
                            .map(|a| a.iter().all(|b| b["type"] == "tool_result"))
                            .unwrap_or(false)
                    {
                        last["content"].as_array_mut().unwrap().push(block);
                        continue;
                    }
                }
                out.push(json!({"role": "user", "content": [block]}));
            }
        }
    }
    (system, out)
}

pub async fn chat(
    e: &Endpoint,
    model: &str,
    messages: &[Message],
    tools: &[Value],
    params: &GenParams,
    mut on_delta: impl FnMut(Delta),
) -> Result<ChatResponse> {
    let t0 = std::time::Instant::now();
    let (system, msgs) = convert(messages);
    let mut body = json!({
        "model": model,
        "max_tokens": params.max_tokens.unwrap_or(16000),
        "stream": true,
        "messages": msgs,
    });
    if let Some(t) = params.temperature {
        body["temperature"] = json!(t.min(1.0));
    }
    if let Some(k) = params.top_k {
        body["top_k"] = json!(k);
    }
    for (k, v) in &params.extra {
        body[k] = v.clone();
    }
    if !system.is_empty() {
        body["system"] = json!(system);
    }
    if !tools.is_empty() {
        body["tools"] = Value::Array(
            tools
                .iter()
                .map(|t| {
                    let f = &t["function"];
                    json!({"name": f["name"], "description": f["description"], "input_schema": f["parameters"]})
                })
                .collect(),
        );
    }
    let resp = req(
        e,
        reqwest::Client::new()
            .post(format!("{}/messages", e.base_url.trim_end_matches('/')))
            .json(&body),
    )
    .send()
    .await?;
    if !resp.status().is_success() {
        let st = resp.status();
        let t = resp.text().await.unwrap_or_default();
        bail!("anthropic HTTP {st}: {}", crate::types::truncate(&t, 800));
    }
    let mut out = ChatResponse::default();
    let mut blocks: BTreeMap<u64, (String, String, String)> = BTreeMap::new(); // idx -> (id, name, json)
    let mut stream = resp.bytes_stream();
    let mut buf = String::new();
    while let Some(chunk) = stream.next().await {
        buf.push_str(&String::from_utf8_lossy(&chunk?));
        while let Some(pos) = buf.find('\n') {
            let line = buf[..pos].trim().to_string();
            buf.drain(..=pos);
            let Some(data) = line.strip_prefix("data:") else {
                continue;
            };
            let Ok(v) = serde_json::from_str::<Value>(data.trim()) else {
                continue;
            };
            match v["type"].as_str().unwrap_or("") {
                "message_start" => {
                    out.prompt_tokens = v["message"]["usage"]["input_tokens"].as_u64().unwrap_or(0)
                }
                "content_block_start" => {
                    let cb = &v["content_block"];
                    if cb["type"] == "tool_use" {
                        blocks.insert(
                            v["index"].as_u64().unwrap_or(0),
                            (
                                cb["id"].as_str().unwrap_or_default().into(),
                                cb["name"].as_str().unwrap_or_default().into(),
                                String::new(),
                            ),
                        );
                    }
                }
                "content_block_delta" => {
                    let d = &v["delta"];
                    match d["type"].as_str().unwrap_or("") {
                        "text_delta" => {
                            if out.ttft == 0.0 {
                                out.ttft = t0.elapsed().as_secs_f64();
                            }
                            let t = d["text"].as_str().unwrap_or("");
                            out.content.push_str(t);
                            on_delta(Delta::Text(t));
                        }
                        "thinking_delta" => {
                            let t = d["thinking"].as_str().unwrap_or("");
                            out.reasoning.push_str(t);
                            on_delta(Delta::Reasoning(t));
                        }
                        "input_json_delta" => {
                            if let Some(b) = blocks.get_mut(&v["index"].as_u64().unwrap_or(0)) {
                                b.2.push_str(d["partial_json"].as_str().unwrap_or(""));
                            }
                        }
                        _ => {}
                    }
                }
                "message_delta" => {
                    out.completion_tokens = v["usage"]["output_tokens"]
                        .as_u64()
                        .unwrap_or(out.completion_tokens);
                    out.finish_reason = v["delta"]["stop_reason"].as_str().map(String::from);
                }
                "error" => bail!("anthropic: {}", v["error"]["message"]),
                _ => {}
            }
        }
    }
    out.seconds = t0.elapsed().as_secs_f64();
    out.tokens_per_sec = out.completion_tokens as f64 / (out.seconds - out.ttft).max(0.001);
    for (_, (id, name, args)) in blocks {
        out.tool_calls.push(ToolCall {
            id,
            kind: "function".into(),
            function: FunctionCall {
                name,
                arguments: if args.is_empty() { "{}".into() } else { args },
            },
        });
    }
    Ok(out)
}
