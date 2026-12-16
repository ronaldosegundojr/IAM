//! Controle do navegador do usuário (Chrome/Edge/Chromium/Brave) via Chrome DevTools Protocol.
//! O IAM abre o navegador com um perfil próprio (~/.iam/browser-profile), onde os logins ficam salvos,
//! ou se conecta a um navegador já aberto com --remote-debugging-port.

use super::{Category, Tool, ToolCtx};
use crate::types::{truncate, ToolSpec};
use anyhow::{anyhow, bail, Result};
use async_trait::async_trait;
use futures::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, oneshot, Mutex};
use tokio_tungstenite::tungstenite::Message as WsMsg;

pub struct Browser;

pub struct Cdp {
    /// "proprio" (navegador do IAM, perfil próprio) ou "usuario" (Chrome/Edge do usuário, já aberto)
    pub mode: String,
    tx: mpsc::UnboundedSender<String>,
    pending: Arc<Mutex<HashMap<u64, oneshot::Sender<Value>>>>,
    next: AtomicU64,
    /// sessão CDP da aba controlada (Target.attachToTarget flatten)
    session: std::sync::Mutex<String>,
    target: std::sync::Mutex<String>,
    closed: Arc<std::sync::atomic::AtomicBool>,
}

pub fn is_mutating(a: &Value) -> bool {
    !matches!(
        a["action"].as_str().unwrap_or(""),
        "text" | "elements" | "tabs" | "screenshot" | "status"
    )
}

fn find_browser(cfg_path: &Option<String>) -> Option<PathBuf> {
    if let Some(p) = cfg_path {
        return Some(PathBuf::from(p));
    }
    let candidates: Vec<String> = if cfg!(windows) {
        let pf = std::env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".into());
        let pf86 =
            std::env::var("ProgramFiles(x86)").unwrap_or_else(|_| r"C:\Program Files (x86)".into());
        let local = std::env::var("LOCALAPPDATA").unwrap_or_default();
        vec![
            format!(r"{pf}\Google\Chrome\Application\chrome.exe"),
            format!(r"{pf86}\Google\Chrome\Application\chrome.exe"),
            format!(r"{local}\Google\Chrome\Application\chrome.exe"),
            format!(r"{pf86}\Microsoft\Edge\Application\msedge.exe"),
            format!(r"{pf}\Microsoft\Edge\Application\msedge.exe"),
            format!(r"{pf}\BraveSoftware\Brave-Browser\Application\brave.exe"),
        ]
    } else {
        [
            "google-chrome",
            "google-chrome-stable",
            "chromium",
            "chromium-browser",
            "microsoft-edge",
            "brave-browser",
        ]
        .iter()
        .filter_map(|b| which::which(b).ok().map(|p| p.display().to_string()))
        .collect()
    };
    candidates
        .into_iter()
        .map(PathBuf::from)
        .find(|p| p.exists())
}

pub fn is_root() -> bool {
    cfg!(unix)
        && std::process::Command::new("id")
            .arg("-u")
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim() == "0")
            .unwrap_or(false)
}

/// Pastas de perfil padrão dos navegadores instalados (onde o Chrome grava DevToolsActivePort).
pub fn user_profile_dirs() -> Vec<(String, PathBuf)> {
    let mut v = vec![];
    if cfg!(windows) {
        let local = PathBuf::from(std::env::var("LOCALAPPDATA").unwrap_or_default());
        v.push(("Chrome".into(), local.join(r"Google\Chrome\User Data")));
        v.push(("Edge".into(), local.join(r"Microsoft\Edge\User Data")));
        v.push(("Brave".into(), local.join(r"BraveSoftware\Brave-Browser\User Data")));
        v.push(("Chrome Beta".into(), local.join(r"Google\Chrome Beta\User Data")));
    } else if cfg!(target_os = "macos") {
        let h = dirs::home_dir().unwrap_or_default().join("Library/Application Support");
        v.push(("Chrome".into(), h.join("Google/Chrome")));
        v.push(("Edge".into(), h.join("Microsoft Edge")));
        v.push(("Brave".into(), h.join("BraveSoftware/Brave-Browser")));
    } else {
        let h = dirs::home_dir().unwrap_or_default().join(".config");
        v.push(("Chrome".into(), h.join("google-chrome")));
        v.push(("Chromium".into(), h.join("chromium")));
        v.push(("Edge".into(), h.join("microsoft-edge")));
        v.push(("Brave".into(), h.join("BraveSoftware/Brave-Browser")));
    }
    v
}

/// Lê DevToolsActivePort (linha 1: porta, linha 2: caminho do websocket do navegador).
fn active_port(dir: &std::path::Path) -> Option<(u16, String)> {
    let s = std::fs::read_to_string(dir.join("DevToolsActivePort")).ok()?;
    let mut it = s.lines().map(str::trim).filter(|l| !l.is_empty());
    let port: u16 = it.next()?.parse().ok()?;
    let path = it.next().unwrap_or("/devtools/browser").to_string();
    Some((port, path))
}

fn port_open(port: u16) -> bool {
    std::net::TcpStream::connect_timeout(
        &std::net::SocketAddr::from(([127, 0, 0, 1], port)),
        Duration::from_millis(400),
    )
    .is_ok()
}

pub const USER_MODE_HELP: &str = "Para o IAM usar o SEU navegador (com seus logins, sem extensão):\n\
  1. Use o Chrome 144 ou mais novo (ou um Edge equivalente) e deixe-o aberto.\n\
  2. Abra chrome://inspect/#remote-debugging (no Edge: edge://inspect/#remote-debugging) e ative a depuração remota.\n\
  3. Quando o IAM conectar, o navegador mostra um pedido de permissão: clique em Permitir.\n\
  Enquanto estiver conectado, aparece a faixa \"controlado por software de teste automatizado\".\n\
  Sem isso, use browser{mode:\"proprio\"}: o IAM abre o próprio navegador com um perfil separado.";

async fn json_version(port: u16) -> Option<Value> {
    reqwest::Client::new()
        .get(format!("http://127.0.0.1:{port}/json/version"))
        .timeout(Duration::from_secs(2))
        .send()
        .await
        .ok()?
        .json()
        .await
        .ok()
}

impl Cdp {
    /// Conecta no modo pedido ("proprio" | "usuario"); "auto" tenta o do usuário e cai para o próprio.
    pub async fn connect(ctx: &ToolCtx, mode: &str) -> Result<Self> {
        match mode {
            "usuario" | "user" => Self::connect_user().await,
            "auto" => match Self::connect_user().await {
                Ok(c) => Ok(c),
                Err(_) => Self::connect_own(ctx).await,
            },
            _ => Self::connect_own(ctx).await,
        }
    }

    async fn connect_user() -> Result<Self> {
        let mut found = vec![];
        for (name, dir) in user_profile_dirs() {
            if let Some((port, path)) = active_port(&dir) {
                if port_open(port) {
                    found.push((name, format!("ws://127.0.0.1:{port}{path}")));
                }
            }
        }
        let Some((name, ws)) = found.into_iter().next() else {
            bail!("não encontrei um Chrome/Edge aberto com a depuração remota ativada.\n{USER_MODE_HELP}");
        };
        let c = tokio::time::timeout(Duration::from_secs(90), Self::open_ws(&ws, "usuario"))
            .await
            .map_err(|_| anyhow!("o {name} não autorizou a conexão a tempo (clique em Permitir no aviso do navegador)"))?
            .map_err(|e| anyhow!("falha ao conectar no {name}: {e}\n{USER_MODE_HELP}"))?;
        // trabalha numa aba nova para não mexer na página que o usuário está vendo
        let t = c
            .call_browser("Target.createTarget", json!({"url": "about:blank"}))
            .await?;
        c.attach_target(t["targetId"].as_str().unwrap_or("")).await?;
        Ok(c)
    }

    async fn connect_own(ctx: &ToolCtx) -> Result<Self> {
        let port = ctx.cfg.browser.debug_port;
        let profile = ctx
            .cfg
            .browser
            .user_data_dir
            .clone()
            .map(PathBuf::from)
            .unwrap_or_else(|| crate::config::iam_home().join("browser-profile"));
        if json_version(port).await.is_none() {
            let exe = find_browser(&ctx.cfg.browser.chrome_path).ok_or_else(|| {
                anyhow!("Chrome/Edge não encontrado. Defina browser.chrome_path no config.toml")
            })?;
            std::fs::create_dir_all(&profile)?;
            let mut cmd = std::process::Command::new(&exe);
            // sem tela (servidor/SSH) ou pedido no config: modo headless
            let no_display = cfg!(unix)
                && !cfg!(target_os = "macos")
                && std::env::var("DISPLAY").is_err()
                && std::env::var("WAYLAND_DISPLAY").is_err();
            if ctx.cfg.browser.headless || no_display {
                cmd.args(["--headless=new", "--window-size=1440,900"]);
            }
            if is_root() {
                cmd.arg("--no-sandbox");
            }
            cmd.stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null());
            cmd.arg(format!("--remote-debugging-port={port}"))
                .arg(format!("--user-data-dir={}", profile.display()))
                .args([
                    "--no-first-run",
                    "--no-default-browser-check",
                    "about:blank",
                ])
                .spawn()
                .map_err(|e| anyhow!("falha ao abrir {}: {e}", exe.display()))?;
            for _ in 0..60 {
                tokio::time::sleep(Duration::from_millis(250)).await;
                if json_version(port).await.is_some() {
                    break;
                }
            }
        }
        let ws = match json_version(port).await {
            Some(v) => v["webSocketDebuggerUrl"].as_str().unwrap_or("").to_string(),
            None => match active_port(&profile) {
                Some((p, path)) => format!("ws://127.0.0.1:{p}{path}"),
                None => bail!("o navegador não respondeu na porta {port}"),
            },
        };
        let c = Self::open_ws(&ws, "proprio").await?;
        let page = c.pages().await?.into_iter().next();
        let id = match page {
            Some(p) => p["targetId"].as_str().unwrap_or("").to_string(),
            None => c
                .call_browser("Target.createTarget", json!({"url": "about:blank"}))
                .await?["targetId"]
                .as_str()
                .unwrap_or("")
                .to_string(),
        };
        c.attach_target(&id).await?;
        Ok(c)
    }

    async fn open_ws(ws: &str, mode: &str) -> Result<Self> {
        let (stream, _) = tokio_tungstenite::connect_async(ws).await?;
        let (mut sink, mut source) = stream.split();
        let (tx, mut rx) = mpsc::unbounded_channel::<String>();
        let pending: Arc<Mutex<HashMap<u64, oneshot::Sender<Value>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let closed = Arc::new(std::sync::atomic::AtomicBool::new(false));
        tokio::spawn(async move {
            while let Some(m) = rx.recv().await {
                if sink.send(WsMsg::Text(m.into())).await.is_err() {
                    break;
                }
            }
        });
        let p2 = pending.clone();
        let cl = closed.clone();
        tokio::spawn(async move {
            while let Some(Ok(m)) = source.next().await {
                if let WsMsg::Text(t) = m {
                    if let Ok(v) = serde_json::from_str::<Value>(&t) {
                        if let Some(id) = v["id"].as_u64() {
                            if let Some(s) = p2.lock().await.remove(&id) {
                                let _ = s.send(v);
                            }
                        }
                    }
                }
            }
            cl.store(true, Ordering::SeqCst);
        });
        Ok(Cdp {
            mode: mode.into(),
            tx,
            pending,
            next: AtomicU64::new(1),
            session: std::sync::Mutex::new(String::new()),
            target: std::sync::Mutex::new(String::new()),
            closed,
        })
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    pub fn current_target(&self) -> String {
        self.target.lock().unwrap().clone()
    }

    async fn attach_target(&self, target_id: &str) -> Result<()> {
        let r = self
            .call_browser(
                "Target.attachToTarget",
                json!({"targetId": target_id, "flatten": true}),
            )
            .await?;
        *self.session.lock().unwrap() = r["sessionId"].as_str().unwrap_or("").to_string();
        *self.target.lock().unwrap() = target_id.to_string();
        self.call("Page.enable", json!({})).await?;
        self.call("Runtime.enable", json!({})).await?;
        Ok(())
    }

    async fn send(&self, method: &str, params: Value, session: Option<String>) -> Result<Value> {
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().await.insert(id, tx);
        let mut msg = json!({"id": id, "method": method, "params": params});
        if let Some(s) = session.filter(|s| !s.is_empty()) {
            msg["sessionId"] = json!(s);
        }
        self.tx
            .send(msg.to_string())
            .map_err(|_| anyhow!("conexão com o navegador caiu"))?;
        let v = tokio::time::timeout(Duration::from_secs(60), rx)
            .await
            .map_err(|_| anyhow!("CDP: tempo esgotado em {method}"))?
            .map_err(|_| anyhow!("conexão com o navegador caiu"))?;
        if let Some(e) = v.get("error") {
            bail!("CDP {method}: {}", e["message"]);
        }
        Ok(v["result"].clone())
    }

    /// Comando na aba controlada.
    pub async fn call(&self, method: &str, params: Value) -> Result<Value> {
        let s = self.session.lock().unwrap().clone();
        self.send(method, params, Some(s)).await
    }

    /// Comando no navegador (abas, janelas).
    pub async fn call_browser(&self, method: &str, params: Value) -> Result<Value> {
        self.send(method, params, None).await
    }

    async fn pages(&self) -> Result<Vec<Value>> {
        let ts = self.call_browser("Target.getTargets", json!({})).await?;
        Ok(ts["targetInfos"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter(|t| {
                        t["type"] == "page"
                            && !t["url"].as_str().unwrap_or("").starts_with("devtools://")
                    })
                    .cloned()
                    .collect()
            })
            .unwrap_or_default())
    }

    pub async fn eval(&self, js: &str) -> Result<Value> {
        let r = self
            .call(
                "Runtime.evaluate",
                json!({"expression": js, "returnByValue": true, "awaitPromise": true}),
            )
            .await?;
        if let Some(ex) = r.get("exceptionDetails") {
            bail!(
                "erro de JavaScript: {}",
                ex["exception"]["description"]
                    .as_str()
                    .unwrap_or(&ex.to_string())
            );
        }
        Ok(r["result"]["value"].clone())
    }

    async fn wait_load(&self) {
        for _ in 0..60 {
            tokio::time::sleep(Duration::from_millis(300)).await;
            if let Ok(v) = self.eval("document.readyState").await {
                if v == "complete" {
                    return;
                }
            }
        }
    }

    async fn key(&self, key: &str) -> Result<()> {
        let (code, vk) = match key {
            "Enter" => ("Enter", 13),
            "Tab" => ("Tab", 9),
            "Escape" => ("Escape", 27),
            "Backspace" => ("Backspace", 8),
            "ArrowDown" => ("ArrowDown", 40),
            "ArrowUp" => ("ArrowUp", 38),
            _ => (key, 0),
        };
        let text = if key == "Enter" { "\r" } else { "" };
        self.call(
            "Input.dispatchKeyEvent",
            json!({"type":"keyDown","key":key,"code":code,"windowsVirtualKeyCode":vk,"text":text}),
        )
        .await?;
        self.call(
            "Input.dispatchKeyEvent",
            json!({"type":"keyUp","key":key,"code":code,"windowsVirtualKeyCode":vk}),
        )
        .await?;
        Ok(())
    }
}

/// Situação dos dois modos, para o agente e para o usuário.
pub async fn status(cfg: &crate::config::Config) -> String {
    let mut out = vec![];
    let own_port = cfg.browser.debug_port;
    out.push(format!(
        "proprio: {} (perfil {}, porta {own_port}{})",
        if json_version(own_port).await.is_some() {
            "aberto"
        } else {
            "fechado; abre sozinho no primeiro uso"
        },
        cfg.browser.user_data_dir.clone().unwrap_or_else(|| crate::config::iam_home()
            .join("browser-profile")
            .display()
            .to_string()),
        if cfg.browser.headless { ", sem janela" } else { "" }
    ));
    let mut any = false;
    for (name, dir) in user_profile_dirs() {
        if !dir.exists() {
            continue;
        }
        let st = match active_port(&dir) {
            Some((p, _)) if port_open(p) => {
                any = true;
                format!("pronto (depuração remota ativa na porta {p})")
            }
            Some(_) => "depuração remota ativada antes, mas o navegador está fechado".into(),
            None => "instalado; depuração remota desativada".into(),
        };
        out.push(format!("usuario/{name}: {st}"));
    }
    out.push(format!("modo padrão: {}", cfg.browser.mode));
    if !any {
        out.push(USER_MODE_HELP.into());
    }
    out.join("\n")
}

const ELEMENTS_JS: &str = r#"(() => {
  const sel = 'a[href],button,input,select,textarea,[role=button],[role=link],[role=tab],[role=menuitem],[contenteditable=true],summary';
  const out = []; let i = 0;
  document.querySelectorAll('[data-iam-idx]').forEach(e => e.removeAttribute('data-iam-idx'));
  for (const el of document.querySelectorAll(sel)) {
    const r = el.getBoundingClientRect();
    const st = getComputedStyle(el);
    if (r.width < 2 || r.height < 2 || st.visibility === 'hidden' || st.display === 'none') continue;
    el.setAttribute('data-iam-idx', String(i));
    const label = (el.innerText || el.value || el.getAttribute('aria-label') || el.getAttribute('placeholder') || el.getAttribute('title') || el.getAttribute('name') || '').trim().replace(/\s+/g,' ').slice(0,80);
    const extra = el.tagName === 'A' ? ' -> ' + (el.getAttribute('href')||'').slice(0,80) : (el.type ? ' type=' + el.type : '');
    out.push('[' + i + '] <' + el.tagName.toLowerCase() + extra + '> ' + label);
    if (++i >= 250) break;
  }
  return location.href + '\n' + document.title + '\n' + out.join('\n');
})()"#;

fn target_js(a: &Value) -> Result<String> {
    if let Some(i) = a["index"].as_u64() {
        return Ok(format!("document.querySelector('[data-iam-idx=\"{i}\"]')"));
    }
    if let Some(s) = a["selector"].as_str() {
        return Ok(format!(
            "document.querySelector({})",
            serde_json::to_string(s)?
        ));
    }
    bail!("informe index (de action=elements) ou selector CSS")
}

#[async_trait]
impl Tool for Browser {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "browser".into(),
            description: "Controla um navegador Chrome/Edge. mode: \"proprio\" = navegador do IAM com perfil separado \
                (padrão; logins feitos nele ficam salvos), \"usuario\" = o Chrome/Edge que o usuário já tem aberto, com os logins dele \
                (sem extensão; o usuário precisa ter ativado chrome://inspect/#remote-debugging e aceitar o pedido). \
                No modo usuario o IAM trabalha numa aba nova. Ações: status (mostra os modos disponíveis), \
                navigate{url}, text (texto visível da página), elements (lista numerada de links/botões/campos), \
                click{index|selector}, type{index|selector,text,submit?}, key{key: Enter|Tab|Escape|ArrowDown}, \
                scroll{dy}, back, screenshot (salva PNG e devolve o caminho), eval{script}, tabs, new_tab{url}, switch_tab{index}. \
                Fluxo típico: navigate → elements → click/type → text."
                .into(),
            parameters: json!({"type":"object","properties":{
                "action":{"type":"string","enum":["status","navigate","text","elements","click","type","key","scroll","back","screenshot","eval","tabs","new_tab","switch_tab","close_tab"]},
                "mode":{"type":"string","enum":["proprio","usuario"],"description":"Qual navegador usar (padrão: browser.mode do config)"},
                "url":{"type":"string"},"index":{"type":"integer"},"selector":{"type":"string"},
                "text":{"type":"string"},"submit":{"type":"boolean"},"key":{"type":"string"},
                "dy":{"type":"integer"},"script":{"type":"string"}
            },"required":["action"]}),
        }
    }
    fn category(&self) -> Category {
        Category::Browser
    }
    fn subject(&self, a: &Value) -> String {
        format!(
            "{} {}",
            a["action"].as_str().unwrap_or(""),
            a["url"]
                .as_str()
                .or(a["text"].as_str())
                .or(a["selector"].as_str())
                .unwrap_or("")
        )
    }
    async fn run(&self, a: Value, ctx: &ToolCtx) -> Result<String> {
        let action = a["action"].as_str().unwrap_or("text");
        if action == "status" {
            return Ok(status(&ctx.cfg).await);
        }
        let want = a["mode"]
            .as_str()
            .map(|m| if m == "user" { "usuario" } else { m }.to_string())
            .unwrap_or_else(|| ctx.cfg.browser.mode.clone());
        let mut guard = ctx.browser.lock().await;
        let reuse = match guard.as_ref() {
            Some(c) if !c.is_closed() && (c.mode == want || want == "auto") => {
                c.eval("1").await.is_ok()
            }
            _ => false,
        };
        if !reuse {
            *guard = Some(Cdp::connect(ctx, &want).await?);
        }
        match action {
            "tabs" => {
                let c = guard.as_ref().unwrap();
                let cur = c.current_target();
                let pages = c.pages().await?;
                return Ok(pages
                    .iter()
                    .enumerate()
                    .map(|(i, t)| {
                        format!(
                            "[{i}]{} {} — {}",
                            if t["targetId"].as_str() == Some(cur.as_str()) { " (controlada)" } else { "" },
                            t["title"].as_str().unwrap_or(""),
                            t["url"].as_str().unwrap_or("")
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n"));
            }
            "new_tab" => {
                let c = guard.as_ref().unwrap();
                let url = a["url"].as_str().unwrap_or("about:blank");
                let t = c
                    .call_browser("Target.createTarget", json!({"url": url}))
                    .await?;
                c.attach_target(t["targetId"].as_str().unwrap_or("")).await?;
                c.wait_load().await;
                return Ok(format!("nova aba aberta em {url}"));
            }
            "switch_tab" => {
                let c = guard.as_ref().unwrap();
                let pages = c.pages().await?;
                let i = a["index"].as_u64().unwrap_or(0) as usize;
                let t = pages.get(i).ok_or_else(|| anyhow!("aba {i} não existe (veja action=tabs)"))?;
                let id = t["targetId"].as_str().unwrap_or("").to_string();
                let _ = c
                    .call_browser("Target.activateTarget", json!({"targetId": id}))
                    .await;
                c.attach_target(&id).await?;
                return Ok(format!("aba ativa: {}", t["url"]));
            }
            "close_tab" => {
                let c = guard.as_ref().unwrap();
                let id = c.current_target();
                c.call_browser("Target.closeTarget", json!({"targetId": id}))
                    .await?;
                *guard = None;
                return Ok("aba fechada".into());
            }
            _ => {}
        }
        let c = guard.as_ref().unwrap();
        Ok(match action {
            "navigate" => {
                let mut url = a["url"]
                    .as_str()
                    .ok_or_else(|| anyhow!("url obrigatória"))?
                    .to_string();
                let has_scheme = url.contains("://")
                    || ["about:", "data:", "file:", "chrome:", "edge:", "javascript:"]
                        .iter()
                        .any(|s| url.starts_with(s));
                if !has_scheme {
                    url = format!("https://{url}");
                }
                c.call("Page.navigate", json!({"url": url})).await?;
                c.wait_load().await;
                let title = c.eval("document.title").await.unwrap_or_default();
                format!("Aberto: {url}\nTítulo: {}", title.as_str().unwrap_or(""))
            }
            "text" => {
                let v = c.eval("location.href + '\\n' + document.title + '\\n\\n' + (document.body ? document.body.innerText : '')").await?;
                truncate(v.as_str().unwrap_or(""), 40000)
            }
            "elements" => truncate(c.eval(ELEMENTS_JS).await?.as_str().unwrap_or(""), 30000),
            "click" => {
                let t = target_js(&a)?;
                let r = c.eval(&format!("(() => {{ const el = {t}; if (!el) return 'elemento não encontrado'; el.scrollIntoView({{block:'center'}}); el.click(); return 'clicado: ' + (el.innerText||el.value||el.tagName).trim().slice(0,80); }})()")).await?;
                tokio::time::sleep(Duration::from_millis(600)).await;
                c.wait_load().await;
                r.as_str().unwrap_or("").to_string()
            }
            "type" => {
                let t = target_js(&a)?;
                let text = a["text"].as_str().unwrap_or("");
                let r = c.eval(&format!("(() => {{ const el = {t}; if (!el) return 'elemento não encontrado'; el.scrollIntoView({{block:'center'}}); el.focus(); if ('value' in el) {{ el.value=''; }} return 'ok'; }})()")).await?;
                if r != "ok" {
                    return Ok(r.as_str().unwrap_or("").into());
                }
                c.call("Input.insertText", json!({"text": text})).await?;
                if a["submit"].as_bool().unwrap_or(false) {
                    c.key("Enter").await?;
                    tokio::time::sleep(Duration::from_millis(800)).await;
                    c.wait_load().await;
                }
                format!("digitado {} caracteres", text.chars().count())
            }
            "key" => {
                c.key(a["key"].as_str().unwrap_or("Enter")).await?;
                "tecla enviada".into()
            }
            "scroll" => {
                c.eval(&format!(
                    "window.scrollBy(0, {})",
                    a["dy"].as_i64().unwrap_or(800)
                ))
                .await?;
                "rolado".into()
            }
            "back" => {
                c.eval("history.back()").await?;
                c.wait_load().await;
                "voltou".into()
            }
            "screenshot" => {
                use base64::Engine;
                let r = c
                    .call("Page.captureScreenshot", json!({"format": "png"}))
                    .await?;
                let data = base64::engine::general_purpose::STANDARD
                    .decode(r["data"].as_str().unwrap_or(""))?;
                let dir = crate::config::iam_home().join("screenshots");
                std::fs::create_dir_all(&dir)?;
                let p = dir.join(format!(
                    "{}.png",
                    chrono::Local::now().format("%Y%m%d-%H%M%S")
                ));
                std::fs::write(&p, data)?;
                format!("captura salva em {}", p.display())
            }
            "eval" => {
                let v = c
                    .eval(a["script"].as_str().unwrap_or("document.title"))
                    .await?;
                truncate(
                    &if v.is_string() {
                        v.as_str().unwrap().to_string()
                    } else {
                        v.to_string()
                    },
                    20000,
                )
            }
            other => bail!("ação desconhecida: {other}"),
        })
    }
}
