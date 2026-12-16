//! Cliente MCP (Model Context Protocol): transporte stdio e HTTP "streamable".
//! As ferramentas de cada servidor aparecem para o modelo como mcp__<servidor>__<ferramenta>.

use crate::resources::McpServerCfg;
use crate::types::ToolSpec;
use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{oneshot, Mutex};

const PROTOCOL: &str = "2025-06-18";

type Pending = Arc<Mutex<HashMap<u64, oneshot::Sender<Value>>>>;

enum Transport {
    Stdio {
        stdin: Mutex<tokio::process::ChildStdin>,
        pending: Pending,
        _child: Mutex<tokio::process::Child>,
    },
    Http {
        url: String,
        headers: Vec<(String, String)>,
        session: Mutex<Option<String>>,
    },
    /// Transporte HTTP+SSE antigo (servidores com URL terminando em /sse)
    Sse {
        post_url: String,
        headers: Vec<(String, String)>,
        pending: Pending,
    },
}

pub struct McpClient {
    pub name: String,
    transport: Transport,
    next: AtomicU64,
    pub tools: Vec<Value>,
    pub instructions: Option<String>,
}

fn expand_env(s: &str) -> String {
    let re = regex::Regex::new(r"\$\{([A-Za-z0-9_]+)(?::-([^}]*))?\}").unwrap();
    re.replace_all(s, |c: &regex::Captures| {
        std::env::var(&c[1])
            .ok()
            .or_else(|| {
                if &c[1] == "HOME" || &c[1] == "USERPROFILE" {
                    dirs::home_dir().map(|h| h.display().to_string())
                } else {
                    None
                }
            })
            .unwrap_or_else(|| c.get(2).map(|m| m.as_str().to_string()).unwrap_or_default())
    })
    .to_string()
}

impl McpClient {
    pub async fn connect(name: &str, cfg: &McpServerCfg) -> Result<Self> {
        let transport = if let Some(url) = &cfg.url {
            let url = expand_env(url);
            let mut headers: Vec<(String, String)> = cfg
                .headers
                .iter()
                .map(|(k, v)| (k.clone(), expand_env(v)))
                .collect();
            if !headers
                .iter()
                .any(|(k, _)| k.eq_ignore_ascii_case("authorization"))
            {
                if let Some(t) = crate::connectors::access_token(name).await {
                    headers.push(("Authorization".into(), format!("Bearer {t}")));
                }
            }
            if cfg.kind.as_deref() == Some("sse") || url.trim_end_matches('/').ends_with("/sse") {
                Self::sse_transport(name, &url, headers).await?
            } else {
                Transport::Http {
                    url,
                    headers,
                    session: Mutex::new(None),
                }
            }
        } else {
            let cmd = cfg
                .command
                .as_deref()
                .ok_or_else(|| anyhow!("servidor MCP '{name}' sem command/url"))?;
            let cmd = expand_env(cmd);
            let exe = which::which(&cmd).unwrap_or_else(|_| cmd.clone().into());
            let mut c = tokio::process::Command::new(exe);
            c.args(cfg.args.iter().map(|a| expand_env(a)))
                .envs(cfg.env.iter().map(|(k, v)| (k.clone(), expand_env(v))))
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::null())
                .kill_on_drop(true);
            #[cfg(windows)]
            {
                c.creation_flags(0x08000000); // CREATE_NO_WINDOW
            }
            let mut child = c
                .spawn()
                .map_err(|e| anyhow!("MCP '{name}': falha ao iniciar '{cmd}': {e}"))?;
            let stdin = child.stdin.take().unwrap();
            let stdout = child.stdout.take().unwrap();
            let pending: Pending = Arc::new(Mutex::new(HashMap::new()));
            let p2 = pending.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(stdout).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let Ok(v) = serde_json::from_str::<Value>(&line) else {
                        continue;
                    };
                    if let Some(id) = v.get("id").and_then(|i| i.as_u64()) {
                        if v.get("method").is_none() {
                            if let Some(tx) = p2.lock().await.remove(&id) {
                                let _ = tx.send(v);
                            }
                        }
                    }
                }
            });
            Transport::Stdio {
                stdin: Mutex::new(stdin),
                pending,
                _child: Mutex::new(child),
            }
        };
        let mut c = McpClient {
            name: name.into(),
            transport,
            next: AtomicU64::new(1),
            tools: vec![],
            instructions: None,
        };
        let init = c
            .request(
                "initialize",
                json!({"protocolVersion": PROTOCOL, "capabilities": {}, "clientInfo": {"name": "iam", "version": env!("CARGO_PKG_VERSION")}}),
            )
            .await?;
        c.instructions = init["instructions"].as_str().map(String::from);
        c.notify("notifications/initialized", json!({})).await?;
        let mut cursor: Option<String> = None;
        loop {
            let params = match &cursor {
                Some(cur) => json!({"cursor": cur}),
                None => json!({}),
            };
            let r = c.request("tools/list", params).await?;
            c.tools
                .extend(r["tools"].as_array().cloned().unwrap_or_default());
            cursor = r["nextCursor"].as_str().map(String::from);
            if cursor.is_none() {
                break;
            }
        }
        Ok(c)
    }

    async fn sse_transport(
        name: &str,
        url: &str,
        headers: Vec<(String, String)>,
    ) -> Result<Transport> {
        let mut rb = reqwest::Client::new()
            .get(url)
            .header("Accept", "text/event-stream");
        for (k, v) in &headers {
            rb = rb.header(k, v);
        }
        let r = rb.send().await?;
        if r.status().as_u16() == 401 {
            bail!("MCP '{name}' exige login: rode `iam connectors login {name}`");
        }
        if !r.status().is_success() {
            bail!("MCP '{name}' SSE HTTP {}", r.status());
        }
        let pending: Pending = Arc::new(Mutex::new(HashMap::new()));
        let p2 = pending.clone();
        let (etx, erx) = oneshot::channel::<String>();
        let base = regex::Regex::new(r"^(https?://[^/]+)")
            .unwrap()
            .captures(url)
            .map(|c| c[1].to_string())
            .unwrap_or_default();
        tokio::spawn(async move {
            use futures::StreamExt;
            let mut etx = Some(etx);
            let mut s = r.bytes_stream();
            let mut buf = String::new();
            let mut event = String::new();
            while let Some(Ok(chunk)) = s.next().await {
                buf.push_str(&String::from_utf8_lossy(&chunk));
                while let Some(i) = buf.find('\n') {
                    let line = buf[..i].trim_end_matches('\r').to_string();
                    buf.drain(..=i);
                    if let Some(e) = line.strip_prefix("event:") {
                        event = e.trim().to_string();
                    } else if let Some(d) = line.strip_prefix("data:") {
                        let d = d.trim();
                        if event == "endpoint" {
                            let u = if d.starts_with("http") {
                                d.to_string()
                            } else {
                                format!("{base}{d}")
                            };
                            if let Some(tx) = etx.take() {
                                let _ = tx.send(u);
                            }
                        } else if let Ok(v) = serde_json::from_str::<Value>(d) {
                            if let Some(id) = v.get("id").and_then(|i| i.as_u64()) {
                                if let Some(tx) = p2.lock().await.remove(&id) {
                                    let _ = tx.send(v);
                                }
                            }
                        }
                    } else if line.is_empty() {
                        event.clear();
                    }
                }
            }
        });
        let post_url = tokio::time::timeout(Duration::from_secs(20), erx)
            .await
            .map_err(|_| anyhow!("MCP '{name}': servidor SSE não enviou o endpoint"))??;
        Ok(Transport::Sse {
            post_url,
            headers,
            pending,
        })
    }

    async fn sse_post(&self, msg: &Value) -> Result<()> {
        let Transport::Sse {
            post_url, headers, ..
        } = &self.transport
        else {
            unreachable!()
        };
        let mut rb = reqwest::Client::new().post(post_url).json(msg);
        for (k, v) in headers {
            rb = rb.header(k, v);
        }
        let r = rb.send().await?;
        if !r.status().is_success() {
            bail!("MCP '{}' POST HTTP {}", self.name, r.status());
        }
        Ok(())
    }

    async fn notify(&self, method: &str, params: Value) -> Result<()> {
        let msg = json!({"jsonrpc": "2.0", "method": method, "params": params});
        match &self.transport {
            Transport::Stdio { stdin, .. } => {
                let mut s = stdin.lock().await;
                s.write_all(format!("{msg}\n").as_bytes()).await?;
                s.flush().await?;
            }
            Transport::Http { .. } => {
                let _ = self.http_send(&msg).await;
            }
            Transport::Sse { .. } => {
                let _ = self.sse_post(&msg).await;
            }
        }
        Ok(())
    }

    async fn http_send(&self, msg: &Value) -> Result<Option<Value>> {
        let Transport::Http {
            url,
            headers,
            session,
        } = &self.transport
        else {
            unreachable!()
        };
        let mut rb = reqwest::Client::new()
            .post(url)
            .header("Accept", "application/json, text/event-stream")
            .header("MCP-Protocol-Version", PROTOCOL)
            .json(msg)
            .timeout(Duration::from_secs(300));
        for (k, v) in headers {
            rb = rb.header(k, v);
        }
        if let Some(s) = session.lock().await.as_ref() {
            rb = rb.header("Mcp-Session-Id", s);
        }
        let r = rb.send().await?;
        if let Some(sid) = r
            .headers()
            .get("mcp-session-id")
            .and_then(|h| h.to_str().ok())
        {
            *session.lock().await = Some(sid.to_string());
        }
        if r.status().as_u16() == 401 {
            bail!(
                "MCP '{}' exige login: rode `iam connectors login {}`",
                self.name,
                self.name
            );
        }
        if !r.status().is_success() {
            bail!("MCP HTTP {}", r.status());
        }
        let ct = r
            .headers()
            .get("content-type")
            .and_then(|h| h.to_str().ok())
            .unwrap_or("")
            .to_string();
        let text = r.text().await?;
        if text.trim().is_empty() {
            return Ok(None);
        }
        if ct.contains("event-stream") {
            let id = msg.get("id").cloned();
            for line in text.lines() {
                if let Some(d) = line.strip_prefix("data:") {
                    if let Ok(v) = serde_json::from_str::<Value>(d.trim()) {
                        if v.get("id") == id.as_ref() {
                            return Ok(Some(v));
                        }
                    }
                }
            }
            return Ok(None);
        }
        Ok(Some(serde_json::from_str(&text)?))
    }

    pub async fn request(&self, method: &str, params: Value) -> Result<Value> {
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        let msg = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        let resp = match &self.transport {
            Transport::Stdio { stdin, pending, .. } => {
                let (tx, rx) = oneshot::channel();
                pending.lock().await.insert(id, tx);
                {
                    let mut s = stdin.lock().await;
                    s.write_all(format!("{msg}\n").as_bytes()).await?;
                    s.flush().await?;
                }
                tokio::time::timeout(Duration::from_secs(300), rx)
                    .await
                    .map_err(|_| anyhow!("MCP '{}': tempo esgotado em {method}", self.name))?
                    .map_err(|_| anyhow!("MCP '{}': processo encerrou", self.name))?
            }
            Transport::Http { .. } => self
                .http_send(&msg)
                .await?
                .ok_or_else(|| anyhow!("MCP '{}': resposta vazia", self.name))?,
            Transport::Sse { pending, .. } => {
                let (tx, rx) = oneshot::channel();
                pending.lock().await.insert(id, tx);
                self.sse_post(&msg).await?;
                tokio::time::timeout(Duration::from_secs(300), rx)
                    .await
                    .map_err(|_| anyhow!("MCP '{}': tempo esgotado em {method}", self.name))?
                    .map_err(|_| anyhow!("MCP '{}': conexão SSE encerrada", self.name))?
            }
        };
        if let Some(e) = resp.get("error") {
            bail!("MCP '{}' erro: {}", self.name, e);
        }
        Ok(resp["result"].clone())
    }

    pub async fn call(&self, tool: &str, args: Value) -> Result<(String, bool)> {
        let r = self
            .request("tools/call", json!({"name": tool, "arguments": args}))
            .await?;
        let is_err = r["isError"].as_bool().unwrap_or(false);
        let mut out = String::new();
        for c in r["content"].as_array().cloned().unwrap_or_default() {
            match c["type"].as_str() {
                Some("text") => out.push_str(c["text"].as_str().unwrap_or("")),
                Some("image") | Some("audio") => {
                    // salva o arquivo para o agente poder abrir (ex.: ferramenta vision)
                    let mime = c["mimeType"].as_str().unwrap_or("application/octet-stream");
                    match save_blob(&self.name, mime, c["data"].as_str().unwrap_or("")) {
                        Ok(p) => out.push_str(&format!("[{mime} salvo em {}]", p.display())),
                        Err(e) => out.push_str(&format!("[{mime} não pôde ser salvo: {e}]")),
                    }
                }
                Some("resource") => {
                    let res = &c["resource"];
                    if let Some(t) = res["text"].as_str() {
                        out.push_str(t);
                    } else if let Some(b) = res["blob"].as_str() {
                        let mime = res["mimeType"].as_str().unwrap_or("application/octet-stream");
                        match save_blob(&self.name, mime, b) {
                            Ok(p) => out.push_str(&format!("[recurso {} salvo em {}]", res["uri"].as_str().unwrap_or(""), p.display())),
                            Err(e) => out.push_str(&format!("[recurso não pôde ser salvo: {e}]")),
                        }
                    } else {
                        out.push_str(&res.to_string());
                    }
                }
                Some("resource_link") => out.push_str(&format!(
                    "[link de recurso: {} {}]",
                    c["name"].as_str().unwrap_or(""),
                    c["uri"].as_str().unwrap_or("")
                )),
                _ => out.push_str(&c.to_string()),
            }
            out.push('\n');
        }
        if out.is_empty() {
            if let Some(sc) = r.get("structuredContent") {
                out = sc.to_string();
            }
        }
        Ok((out, is_err))
    }
}

/// Grava um conteúdo base64 vindo de um MCP em ~/.iam/mcp-files e devolve o caminho.
fn save_blob(server: &str, mime: &str, b64: &str) -> Result<std::path::PathBuf> {
    use base64::Engine;
    let data = base64::engine::general_purpose::STANDARD.decode(b64.trim())?;
    let ext = match mime {
        "image/png" => "png",
        "image/jpeg" | "image/jpg" => "jpg",
        "image/webp" => "webp",
        "image/gif" => "gif",
        "image/svg+xml" => "svg",
        "audio/wav" | "audio/x-wav" => "wav",
        "audio/mpeg" => "mp3",
        "application/pdf" => "pdf",
        "application/gzip" => "gz",
        _ => "bin",
    };
    let dir = crate::config::iam_home().join("mcp-files");
    std::fs::create_dir_all(&dir)?;
    let p = dir.join(format!(
        "{}-{}.{ext}",
        sanitize(server),
        chrono::Local::now().format("%Y%m%d-%H%M%S%3f")
    ));
    std::fs::write(&p, data)?;
    Ok(p)
}

#[derive(Default, Clone)]
pub struct McpManager {
    pub clients: Arc<Vec<Arc<McpClient>>>,
    pub errors: Arc<Vec<(String, String)>>,
}

pub fn sanitize(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

impl McpManager {
    pub async fn start(servers: &std::collections::BTreeMap<String, McpServerCfg>) -> Self {
        let futs = servers
            .iter()
            .filter(|(_, c)| !c.disabled)
            .map(|(n, c)| async move {
                (
                    n.clone(),
                    tokio::time::timeout(Duration::from_secs(60), McpClient::connect(n, c)).await,
                )
            });
        let mut ok = vec![];
        let mut errs = vec![];
        for (n, r) in futures::future::join_all(futs).await {
            match r {
                Ok(Ok(c)) => ok.push(Arc::new(c)),
                Ok(Err(e)) => errs.push((n, e.to_string())),
                Err(_) => errs.push((n, "tempo esgotado ao conectar".into())),
            }
        }
        Self {
            clients: Arc::new(ok),
            errors: Arc::new(errs),
        }
    }

    pub fn specs(&self) -> Vec<ToolSpec> {
        let mut v = vec![];
        for c in self.clients.iter() {
            for t in &c.tools {
                v.push(ToolSpec {
                    name: format!(
                        "mcp__{}__{}",
                        sanitize(&c.name),
                        t["name"].as_str().unwrap_or_default()
                    ),
                    description: format!(
                        "[MCP {}] {}",
                        c.name,
                        t["description"].as_str().unwrap_or_default()
                    ),
                    parameters: t
                        .get("inputSchema")
                        .cloned()
                        .unwrap_or(json!({"type": "object", "properties": {}})),
                });
            }
        }
        v
    }

    pub async fn call(&self, full: &str, args: Value) -> Result<(String, bool)> {
        let rest = full
            .strip_prefix("mcp__")
            .ok_or_else(|| anyhow!("nome MCP inválido"))?;
        for c in self.clients.iter() {
            let pre = format!("{}__", sanitize(&c.name));
            if let Some(tool) = rest.strip_prefix(&pre) {
                return c.call(tool, args).await;
            }
        }
        bail!("servidor MCP para '{full}' não está conectado")
    }
}
