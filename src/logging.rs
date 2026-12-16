//! Logs em JSON Lines: ~/.iam/logs/iam-AAAA-MM-DD.jsonl
//! Registra requisições ao modelo (tokens, tempo, tokens/s), ferramentas, carregamento de modelos e erros.
//! Nível "debug" também grava prompts e respostas completos.

use crate::config::{iam_home, Config};
use serde_json::{json, Value};
use std::io::Write;
use std::sync::{Mutex, OnceLock};

static LEVEL: OnceLock<u8> = OnceLock::new();
static FILE: Mutex<Option<(String, std::fs::File)>> = Mutex::new(None);

pub fn init(cfg: &Config) {
    let lvl = match cfg.logging.level.as_str() {
        "off" => 0,
        "debug" => 2,
        _ => 1,
    };
    let _ = LEVEL.set(lvl);
    // limpeza de logs antigos
    if let Ok(rd) = std::fs::read_dir(dir()) {
        let limit = std::time::SystemTime::now()
            - std::time::Duration::from_secs(cfg.logging.keep_days as u64 * 86400);
        for e in rd.flatten() {
            if e.metadata()
                .and_then(|m| m.modified())
                .map(|t| t < limit)
                .unwrap_or(false)
                && e.file_name().to_string_lossy().starts_with("iam-")
            {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
}

pub fn dir() -> std::path::PathBuf {
    iam_home().join("logs")
}

pub fn debug_enabled() -> bool {
    *LEVEL.get().unwrap_or(&1) >= 2
}

pub fn today_file() -> std::path::PathBuf {
    dir().join(format!(
        "iam-{}.jsonl",
        chrono::Local::now().format("%Y-%m-%d")
    ))
}

/// Grava um evento. `kind`: request, tool, load, download, error, session...
pub fn log(kind: &str, mut data: Value) {
    let lvl = *LEVEL.get().unwrap_or(&1);
    if lvl == 0 {
        return;
    }
    let path = today_file();
    let key = path.display().to_string();
    if let Value::Object(m) = &mut data {
        m.insert("ts".into(), json!(chrono::Local::now().to_rfc3339()));
        m.insert("kind".into(), json!(kind));
        m.insert("pid".into(), json!(std::process::id()));
    }
    let mut g = FILE.lock().unwrap();
    if g.as_ref().map(|(k, _)| k != &key).unwrap_or(true) {
        let _ = std::fs::create_dir_all(dir());
        if let Ok(f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
        {
            *g = Some((key, f));
        }
    }
    if let Some((_, f)) = g.as_mut() {
        let _ = writeln!(f, "{data}");
    }
}

pub fn error(context: &str, e: &dyn std::fmt::Display) {
    log("error", json!({"context": context, "error": e.to_string()}));
}

/// `iam logs`: mostra as últimas linhas formatadas (e acompanha com --follow).
pub async fn show(n: usize, follow: bool, kind: Option<String>) -> anyhow::Result<()> {
    use crate::color::Stylize;
    let p = today_file();
    let fmt = |l: &str| -> Option<String> {
        let v: Value = serde_json::from_str(l).ok()?;
        if let Some(k) = &kind {
            if v["kind"].as_str() != Some(k) {
                return None;
            }
        }
        let ts = v["ts"]
            .as_str()
            .and_then(|t| t.get(11..19))
            .unwrap_or("")
            .to_string();
        let k = v["kind"].as_str().unwrap_or("").to_string();
        let body = match k.as_str() {
            "request" => format!(
                "{} via {} · prompt {} · saída {} · {:.1}s · {:.1} tok/s{}",
                v["model"].as_str().unwrap_or(""),
                v["provider"].as_str().unwrap_or(""),
                v["prompt_tokens"],
                v["completion_tokens"],
                v["seconds"].as_f64().unwrap_or(0.0),
                v["tokens_per_sec"].as_f64().unwrap_or(0.0),
                v["draft_accepted"]
                    .as_u64()
                    .map(|d| format!(" · draft aceitos {d}"))
                    .unwrap_or_default()
            ),
            "tool" => format!(
                "{} {} {}ms{}",
                v["agent"].as_str().unwrap_or(""),
                v["name"].as_str().unwrap_or(""),
                v["ms"],
                if v["error"] == true { " ERRO" } else { "" }
            ),
            _ => {
                let mut c = v.clone();
                for f in ["ts", "kind", "pid"] {
                    c.as_object_mut().map(|m| m.remove(f));
                }
                crate::types::truncate(&c.to_string(), 300)
            }
        };
        let kc = match k.as_str() {
            "error" => k.clone().red().to_string(),
            "request" => k.clone().cyan().to_string(),
            "tool" => k.clone().magenta().to_string(),
            _ => k.clone().yellow().to_string(),
        };
        Some(format!("{} {:<8} {}", ts.dark_grey(), kc, body))
    };
    let content = std::fs::read_to_string(&p).unwrap_or_default();
    let lines: Vec<String> = content.lines().filter_map(fmt).collect();
    for l in lines.iter().skip(lines.len().saturating_sub(n)) {
        println!("{l}");
    }
    println!("{}", format!("({})", p.display()).dark_grey());
    if follow {
        let mut pos = content.len();
        loop {
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            let c = std::fs::read_to_string(&p).unwrap_or_default();
            if c.len() > pos {
                for l in c[pos..].lines().filter_map(fmt) {
                    println!("{l}");
                }
                pos = c.len();
            }
        }
    }
    Ok(())
}
