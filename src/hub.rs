//! Busca e download de modelos: Hugging Face (GGUF direto para a sua pasta), Ollama (pull) e LM Studio (REST v1).

use crate::config::{iam_home, Config};
use anyhow::{anyhow, bail, Result};
use futures::StreamExt;
use serde::Serialize;
use serde_json::{json, Value};
use std::io::Write;
use std::path::PathBuf;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Serialize)]
pub struct HubModel {
    pub id: String,
    pub downloads: u64,
    pub likes: u64,
    pub updated: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct HubFile {
    pub path: String,
    pub size: u64,
}

fn hf() -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent("iam-harness")
        .connect_timeout(Duration::from_secs(15))
        .build()
        .unwrap()
}

fn hf_auth(rb: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
    match std::env::var("HF_TOKEN").or_else(|_| std::env::var("HUGGING_FACE_HUB_TOKEN")) {
        Ok(t) if !t.is_empty() => rb.bearer_auth(t),
        _ => rb,
    }
}

pub async fn search(query: &str, limit: usize) -> Result<Vec<HubModel>> {
    search_sorted(query, limit, "downloads").await
}

/// sort: downloads | likes | lastModified | trendingScore
pub async fn search_sorted(query: &str, limit: usize, sort: &str) -> Result<Vec<HubModel>> {
    let sort = match sort {
        "likes" | "lastModified" | "trendingScore" => sort,
        _ => "downloads",
    };
    let r = hf_auth(hf().get("https://huggingface.co/api/models").query(&[
        ("search", query),
        ("filter", "gguf"),
        ("sort", sort),
        ("direction", "-1"),
        ("limit", &limit.to_string()),
    ]))
    .send()
    .await?;
    if !r.status().is_success() {
        bail!("Hugging Face HTTP {}", r.status());
    }
    let v: Vec<Value> = r.json().await?;
    Ok(v.iter()
        .map(|m| HubModel {
            id: m["id"].as_str().unwrap_or("").into(),
            downloads: m["downloads"].as_u64().unwrap_or(0),
            likes: m["likes"].as_u64().unwrap_or(0),
            updated: m["lastModified"]
                .as_str()
                .unwrap_or("")
                .get(..10)
                .unwrap_or("")
                .into(),
        })
        .collect())
}

pub async fn files(repo: &str) -> Result<Vec<HubFile>> {
    let r = hf_auth(hf().get(format!(
        "https://huggingface.co/api/models/{repo}/tree/main?recursive=true"
    )))
    .send()
    .await?;
    if !r.status().is_success() {
        bail!("repositório {repo}: HTTP {}", r.status());
    }
    let v: Vec<Value> = r.json().await?;
    let mut out: Vec<HubFile> = v
        .iter()
        .filter(|f| {
            f["type"] == "file"
                && f["path"]
                    .as_str()
                    .map(|p| p.to_lowercase().ends_with(".gguf"))
                    .unwrap_or(false)
        })
        .map(|f| HubFile {
            path: f["path"].as_str().unwrap_or("").into(),
            size: f["lfs"]["size"]
                .as_u64()
                .or(f["size"].as_u64())
                .unwrap_or(0),
        })
        .collect();
    out.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(out)
}

pub fn download_dir(cfg: &Config) -> PathBuf {
    cfg.models
        .download_dir
        .clone()
        .map(PathBuf::from)
        .or_else(|| cfg.models.gguf_dirs.first().map(PathBuf::from))
        .unwrap_or_else(|| iam_home().join("models"))
}

/// Progresso: (baixados, total, bytes/s)
pub type Progress<'a> = &'a (dyn Fn(u64, u64, f64) + Send + Sync);

/// Baixa um arquivo do HF com retomada (.part), no layout do LM Studio: <dir>/<dono>/<repo>/<arquivo>.
pub async fn download_file(
    cfg: &Config,
    repo: &str,
    file: &str,
    progress: Progress<'_>,
) -> Result<PathBuf> {
    let dest = download_dir(cfg)
        .join(repo.replace('/', std::path::MAIN_SEPARATOR_STR))
        .join(file);
    if dest.exists() {
        return Ok(dest);
    }
    std::fs::create_dir_all(dest.parent().unwrap())?;
    let part = dest.with_extension("gguf.part");
    let have = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
    let url = format!(
        "https://huggingface.co/{repo}/resolve/main/{}",
        file.split('/')
            .map(urlencoding::encode)
            .collect::<Vec<_>>()
            .join("/")
    );
    let mut rb = hf_auth(hf().get(&url));
    if have > 0 {
        rb = rb.header("Range", format!("bytes={have}-"));
    }
    let r = rb.send().await?;
    if !r.status().is_success() {
        bail!("download {file}: HTTP {}", r.status());
    }
    let resumed = r.status().as_u16() == 206;
    let total = r.content_length().unwrap_or(0) + if resumed { have } else { 0 };
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(resumed)
        .write(true)
        .truncate(!resumed)
        .open(&part)?;
    let mut done = if resumed { have } else { 0 };
    let t0 = Instant::now();
    let start = done;
    let mut last = Instant::now();
    let mut s = r.bytes_stream();
    while let Some(chunk) = s.next().await {
        let chunk = chunk?;
        f.write_all(&chunk)?;
        done += chunk.len() as u64;
        if last.elapsed() > Duration::from_millis(300) {
            let speed = (done - start) as f64 / t0.elapsed().as_secs_f64().max(0.001);
            progress(done, total, speed);
            last = Instant::now();
        }
    }
    f.flush()?;
    drop(f);
    std::fs::rename(&part, &dest)?;
    progress(done, total, 0.0);
    crate::logging::log(
        "download",
        json!({"source": "huggingface", "repo": repo, "file": file, "bytes": done, "seconds": t0.elapsed().as_secs_f64(), "path": dest.display().to_string()}),
    );
    Ok(dest)
}

/// Escolhe o(s) arquivo(s): quantização pedida (ex.: Q4_K_M), todas as partes de modelos divididos e, opcionalmente, o mmproj.
pub fn pick(files: &[HubFile], quant: Option<&str>, with_mmproj: bool) -> Result<Vec<HubFile>> {
    let models: Vec<&HubFile> = files
        .iter()
        .filter(|f| !f.path.to_lowercase().contains("mmproj"))
        .collect();
    let q = quant.unwrap_or("Q4_K_M").to_lowercase();
    let mut chosen: Vec<HubFile> = models
        .iter()
        .filter(|f| f.path.to_lowercase().contains(&q))
        .map(|f| (*f).clone())
        .collect();
    if chosen.is_empty() {
        if quant.is_some() {
            bail!(
                "quantização {q} não encontrada. Arquivos:\n{}",
                models
                    .iter()
                    .map(|f| format!("  {}", f.path))
                    .collect::<Vec<_>>()
                    .join("\n")
            );
        }
        chosen = models
            .iter()
            .min_by_key(|f| f.size)
            .map(|f| vec![(*f).clone()])
            .ok_or_else(|| anyhow!("nenhum .gguf no repositório"))?;
    }
    // se escolheu um arquivo dividido, só um "conjunto"
    if let Some(first) = chosen.first().cloned() {
        if let Some(c) = regex::Regex::new(r"^(.*)-\d{5}-of-\d{5}\.gguf$")
            .unwrap()
            .captures(&first.path)
        {
            let base = c[1].to_string();
            chosen.retain(|f| f.path.starts_with(&base));
        } else {
            chosen.truncate(1);
        }
    }
    if with_mmproj {
        if let Some(mm) = files
            .iter()
            .filter(|f| f.path.to_lowercase().contains("mmproj"))
            .min_by_key(|f| {
                if f.path.to_lowercase().contains("f16") {
                    0
                } else {
                    1
                }
            })
        {
            chosen.push(mm.clone());
        }
    }
    Ok(chosen)
}

// ---------------- Ollama ----------------

pub fn ollama_root(cfg: &Config) -> String {
    cfg.providers
        .get("ollama")
        .map(|p| {
            p.base_url
                .trim_end_matches('/')
                .trim_end_matches("/v1")
                .to_string()
        })
        .unwrap_or_else(|| "http://localhost:11434".into())
}

pub async fn ollama_pull(cfg: &Config, name: &str, progress: Progress<'_>) -> Result<()> {
    let r = reqwest::Client::new()
        .post(format!("{}/api/pull", ollama_root(cfg)))
        .json(&json!({"model": name, "stream": true}))
        .send()
        .await?;
    if !r.status().is_success() {
        bail!("ollama pull: HTTP {}", r.status());
    }
    let mut s = r.bytes_stream();
    let mut buf = String::new();
    let t0 = Instant::now();
    while let Some(c) = s.next().await {
        buf.push_str(&String::from_utf8_lossy(&c?));
        while let Some(i) = buf.find('\n') {
            let line = buf[..i].to_string();
            buf.drain(..=i);
            if let Ok(v) = serde_json::from_str::<Value>(&line) {
                if let Some(e) = v["error"].as_str() {
                    bail!("ollama: {e}");
                }
                let done = v["completed"].as_u64().unwrap_or(0);
                progress(
                    done,
                    v["total"].as_u64().unwrap_or(0),
                    done as f64 / t0.elapsed().as_secs_f64().max(0.001),
                );
            }
        }
    }
    crate::logging::log(
        "download",
        json!({"source": "ollama", "model": name, "seconds": t0.elapsed().as_secs_f64()}),
    );
    Ok(())
}

// ---------------- LM Studio ----------------

pub fn lmstudio_root(cfg: &Config) -> String {
    cfg.providers
        .get("lmstudio")
        .map(|p| {
            p.base_url
                .trim_end_matches('/')
                .trim_end_matches("/v1")
                .to_string()
        })
        .unwrap_or_else(|| "http://localhost:1234".into())
}

fn lms_auth(cfg: &Config, rb: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
    let key = cfg
        .providers
        .get("lmstudio")
        .and_then(|p| crate::config::resolve_key(&p.api_key))
        .or_else(|| std::env::var("LM_API_TOKEN").ok());
    match key {
        Some(k) => rb.bearer_auth(k),
        None => rb,
    }
}

/// Baixa pelo LM Studio (catálogo "dono/modelo" ou link do HF) e acompanha o job.
pub async fn lmstudio_download(
    cfg: &Config,
    model: &str,
    quant: Option<&str>,
    progress: Progress<'_>,
) -> Result<()> {
    let root = lmstudio_root(cfg);
    let c = reqwest::Client::new();
    let mut body = json!({"model": model});
    if let Some(q) = quant {
        body["quantization"] = json!(q);
    }
    let v: Value = lms_auth(
        cfg,
        c.post(format!("{root}/api/v1/models/download")).json(&body),
    )
    .send()
    .await?
    .json()
    .await?;
    if let Some(e) = v.get("error") {
        bail!("LM Studio: {e}");
    }
    if v["status"] == "already_downloaded" {
        return Ok(());
    }
    let job = v["job_id"]
        .as_str()
        .ok_or_else(|| anyhow!("LM Studio não devolveu job_id: {v}"))?
        .to_string();
    loop {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let s: Value = lms_auth(
            cfg,
            c.get(format!("{root}/api/v1/models/download/status/{job}")),
        )
        .send()
        .await?
        .json()
        .await?;
        progress(
            s["downloaded_bytes"].as_u64().unwrap_or(0),
            s["total_size_bytes"].as_u64().unwrap_or(0),
            s["bytes_per_second"].as_f64().unwrap_or(0.0),
        );
        match s["status"].as_str().unwrap_or("") {
            "completed" => break,
            "failed" => bail!("download falhou no LM Studio"),
            _ => {}
        }
    }
    crate::logging::log("download", json!({"source": "lmstudio", "model": model}));
    Ok(())
}

pub fn bar(done: u64, total: u64, speed: f64) -> String {
    let pct = if total > 0 {
        done as f64 / total as f64
    } else {
        0.0
    };
    let w = 30;
    let filled = (pct * w as f64) as usize;
    format!(
        "[{}{}] {:>5.1}% {:.2}/{:.2} GB {:.1} MB/s",
        "█".repeat(filled),
        "░".repeat(w - filled.min(w)),
        pct * 100.0,
        done as f64 / 1e9,
        total as f64 / 1e9,
        speed / 1e6
    )
}
