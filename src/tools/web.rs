//! Pesquisa na web (DuckDuckGo sem chave, SearXNG próprio ou Brave API) e leitura de páginas.

use super::{arg_str, Category, Tool, ToolCtx};
use crate::types::{truncate, ToolSpec};
use anyhow::{bail, Result};
use async_trait::async_trait;
use serde_json::{json, Value};
use std::time::Duration;

const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36";

pub struct WebSearch;
pub struct WebFetch;

fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent(UA)
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap()
}

fn strip_tags(s: &str) -> String {
    let re = regex::Regex::new(r"<[^>]+>").unwrap();
    html_unescape(&re.replace_all(s, ""))
}

fn html_unescape(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#x27;", "'")
        .replace("&#39;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&nbsp;", " ")
}

pub async fn search(ctx: &ToolCtx, q: &str, n: usize) -> Result<Vec<(String, String, String)>> {
    let w = &ctx.cfg.web;
    match w.search_engine.as_str() {
        "searxng" => {
            let base = w
                .searxng_url
                .clone()
                .unwrap_or_else(|| "http://localhost:8888".into());
            let v: Value = client()
                .get(format!("{}/search", base.trim_end_matches('/')))
                .query(&[("q", q), ("format", "json")])
                .send()
                .await?
                .json()
                .await?;
            Ok(v["results"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .iter()
                .take(n)
                .map(|r| {
                    (
                        r["title"].as_str().unwrap_or("").into(),
                        r["url"].as_str().unwrap_or("").into(),
                        r["content"].as_str().unwrap_or("").into(),
                    )
                })
                .collect())
        }
        "brave" => {
            let key = crate::config::resolve_key(&w.brave_api_key)
                .ok_or_else(|| anyhow::anyhow!("web.brave_api_key não configurada"))?;
            let v: Value = client()
                .get("https://api.search.brave.com/res/v1/web/search")
                .header("X-Subscription-Token", key)
                .query(&[("q", q), ("count", &n.to_string())])
                .send()
                .await?
                .json()
                .await?;
            Ok(v["web"]["results"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .iter()
                .map(|r| {
                    (
                        r["title"].as_str().unwrap_or("").into(),
                        r["url"].as_str().unwrap_or("").into(),
                        strip_tags(r["description"].as_str().unwrap_or("")),
                    )
                })
                .collect())
        }
        _ => {
            let html = client()
                .post("https://html.duckduckgo.com/html/")
                .form(&[("q", q), ("kl", "br-pt")])
                .send()
                .await?
                .text()
                .await?;
            let link = regex::Regex::new(
                r#"(?s)<a[^>]*class="result__a"[^>]*href="([^"]+)"[^>]*>(.*?)</a>"#,
            )
            .unwrap();
            let snip =
                regex::Regex::new(r#"(?s)<a[^>]*class="result__snippet"[^>]*>(.*?)</a>"#).unwrap();
            let snippets: Vec<String> = snip
                .captures_iter(&html)
                .map(|c| strip_tags(&c[1]))
                .collect();
            let mut out = vec![];
            for (i, c) in link.captures_iter(&html).enumerate() {
                let mut url = html_unescape(&c[1]);
                if let Some(pos) = url.find("uddg=") {
                    let enc = url[pos + 5..].split('&').next().unwrap_or("");
                    url = urlencoding::decode(enc)
                        .map(|s| s.to_string())
                        .unwrap_or(url);
                }
                if url.contains("duckduckgo.com/y.js") {
                    continue; // anúncio
                }
                out.push((
                    strip_tags(&c[2]),
                    url,
                    snippets.get(i).cloned().unwrap_or_default(),
                ));
                if out.len() >= n {
                    break;
                }
            }
            if out.is_empty() && html.contains("anomaly") {
                bail!("DuckDuckGo bloqueou temporariamente a busca. Configure web.search_engine = \"searxng\" ou \"brave\".");
            }
            Ok(out)
        }
    }
}

#[async_trait]
impl Tool for WebSearch {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "web_search".into(),
            description: "Pesquisa na web e devolve título, URL e trecho de cada resultado. Depois use web_fetch para ler a página.".into(),
            parameters: json!({"type":"object","properties":{
                "query":{"type":"string"},"max_results":{"type":"integer","description":"Padrão 8"}
            },"required":["query"]}),
        }
    }
    fn category(&self) -> Category {
        Category::Net
    }
    async fn run(&self, a: Value, ctx: &ToolCtx) -> Result<String> {
        let q = arg_str(&a, "query")?;
        let r = search(ctx, q, a["max_results"].as_u64().unwrap_or(8) as usize).await?;
        if r.is_empty() {
            return Ok("nenhum resultado".into());
        }
        Ok(r.iter()
            .enumerate()
            .map(|(i, (t, u, s))| format!("{}. {t}\n   {u}\n   {s}", i + 1))
            .collect::<Vec<_>>()
            .join("\n"))
    }
}

pub async fn fetch_text(url: &str, max: usize) -> Result<String> {
    let r = client().get(url).send().await?;
    let st = r.status();
    let ct = r
        .headers()
        .get("content-type")
        .and_then(|h| h.to_str().ok())
        .unwrap_or("")
        .to_string();
    let body = r.bytes().await?;
    if !st.is_success() {
        bail!("HTTP {st} em {url}");
    }
    let text = if ct.contains("html") || body.starts_with(b"<!") || body.starts_with(b"<html") {
        html2text::from_read(&body[..], 120)
    } else if ct.contains("json") || ct.starts_with("text/") || ct.is_empty() {
        String::from_utf8_lossy(&body).to_string()
    } else {
        format!("[conteúdo {ct}, {} bytes — não é texto]", body.len())
    };
    Ok(truncate(&text, max))
}

#[async_trait]
impl Tool for WebFetch {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "web_fetch".into(),
            description: "Baixa uma URL e devolve o conteúdo como texto/markdown (HTML convertido). Para páginas que exigem login ou JavaScript, use a ferramenta browser.".into(),
            parameters: json!({"type":"object","properties":{
                "url":{"type":"string"},"max_chars":{"type":"integer","description":"Padrão 12000"}
            },"required":["url"]}),
        }
    }
    fn category(&self) -> Category {
        Category::Net
    }
    fn subject(&self, a: &Value) -> String {
        a["url"].as_str().unwrap_or("").into()
    }
    async fn run(&self, a: Value, _ctx: &ToolCtx) -> Result<String> {
        fetch_text(
            arg_str(&a, "url")?,
            a["max_chars"].as_u64().unwrap_or(12000) as usize,
        )
        .await
    }
}
