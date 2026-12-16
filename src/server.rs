//! Interface web local: chat com streaming, seleção de modelo, aprovações e lista de recursos.

use crate::agent::Agent;
use crate::session::{self, Runtime};
use crate::tools::{Approval, Approver};
use crate::types::AgentEvent;
use anyhow::Result;
use async_trait::async_trait;
use axum::extract::{Path, Query, State};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{Html, IntoResponse};
use axum::routing::{get, post};
use axum::Json;
use futures::Stream;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::convert::Infallible;
use std::process::{Command as ProcessCommand, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::sync::{broadcast, mpsc, oneshot, Mutex};

const UI: &str = include_str!("../assets/ui.html");
const MARKED: &str = include_str!("../assets/vendor/marked.min.js");
const PURIFY: &str = include_str!("../assets/vendor/purify.min.js");
const HLJS: &str = include_str!("../assets/vendor/highlight.min.js");

fn js(body: &'static str) -> axum::response::Response {
    (
        [
            (
                axum::http::header::CONTENT_TYPE,
                "application/javascript; charset=utf-8",
            ),
            (axum::http::header::CACHE_CONTROL, "max-age=86400"),
        ],
        body,
    )
        .into_response()
}

type Pending = Arc<Mutex<HashMap<String, oneshot::Sender<String>>>>;

struct WebApprover {
    events: mpsc::UnboundedSender<AgentEvent>,
    pending: Pending,
    wait_s: u64,
}

#[async_trait]
impl Approver for WebApprover {
    async fn approve(&self, req: &crate::tools::ApprovalReq) -> Approval {
        let id = uuid::Uuid::new_v4().simple().to_string();
        let (tx, rx) = oneshot::channel();
        self.pending.lock().await.insert(id.clone(), tx);
        let _ = self.events.send(AgentEvent::Approval {
            id: id.clone(),
            tool: req.tool.clone(),
            detail: req.detail.clone(),
            act: req.act.key().into(),
            act_label: if req.tool == "folder_access" { "acesso a pasta".into() } else { req.act.label().into() },
            outside: req.outside,
            scope: req.scope.clone(),
            wait_s: req.wait_s,
        });
        // sem resposta no tempo configurado: nega e o agente segue (não trava com o usuário ausente)
        let wait = if req.wait_s == 0 { 7 * 24 * 3600 } else { req.wait_s };
        let ans = match tokio::time::timeout(std::time::Duration::from_secs(wait), rx).await {
            Ok(Ok(a)) => a,
            Ok(Err(_)) => String::new(),
            Err(_) => {
                self.pending.lock().await.remove(&id);
                let _ = self.events.send(AgentEvent::ApprovalTimeout { id });
                return Approval::Timeout;
            }
        };
        match ans.as_str() {
            "once" => Approval::Once,
            "always" => Approval::Always,
            m if m.starts_with("mode:") => Approval::Mode(m[5..].to_string()),
            _ => Approval::Deny,
        }
    }
    async fn ask(&self, q: &str, options: &[String]) -> String {
        let id = uuid::Uuid::new_v4().simple().to_string();
        let (tx, rx) = oneshot::channel();
        self.pending.lock().await.insert(id.clone(), tx);
        let _ = self.events.send(AgentEvent::Question {
            id: id.clone(),
            question: q.into(),
            options: options.to_vec(),
        });
        let wait = if self.wait_s == 0 { 7 * 24 * 3600 } else { self.wait_s };
        match tokio::time::timeout(std::time::Duration::from_secs(wait), rx).await {
            Ok(Ok(a)) => a,
            _ => {
                self.pending.lock().await.remove(&id);
                let _ = self.events.send(AgentEvent::ApprovalTimeout { id });
                "(o usuário não respondeu: siga com a opção mais razoável, diga qual escolheu e continue)".into()
            }
        }
    }
}

struct WebSession {
    agent: Mutex<Agent>,
    bus: broadcast::Sender<AgentEvent>,
    cancel: Arc<AtomicBool>,
}

#[derive(Clone, serde::Serialize, Default)]
struct Job {
    id: String,
    label: String,
    done: u64,
    total: u64,
    speed: f64,
    status: String,
    error: Option<String>,
}

#[derive(Clone)]
struct App {
    rt_lock: Arc<std::sync::RwLock<Runtime>>,
    jobs: Arc<Mutex<Vec<Job>>>,
    sessions: Arc<Mutex<HashMap<String, Arc<WebSession>>>>,
    pending: Pending,
    model: String,
    mode: String,
}

impl App {
    fn rt(&self) -> Runtime {
        self.rt_lock.read().unwrap().clone()
    }

    /// Relê config, recursos e provedores (depois de salvar ajustes); mantém as conexões MCP.
    async fn reload(&self) {
        let mut r = self.rt();
        if let Ok(cfg) = crate::config::Config::load(&r.cwd) {
            r.resources = Arc::new(crate::resources::Resources::load(&cfg, &r.cwd));
            r.router = crate::llm::Router::from_config(&cfg);
            r.cfg = Arc::new(cfg);
        }
        *self.rt_lock.write().unwrap() = r;
        // conversas em memória são recriadas (com o histórico salvo) para usar a config nova
        self.sessions
            .lock()
            .await
            .retain(|_, s| s.agent.try_lock().is_err());
    }

    async fn session(&self, id: &str) -> Arc<WebSession> {
        let mut g = self.sessions.lock().await;
        if let Some(s) = g.get(id) {
            return s.clone();
        }
        let (tx, mut rx) = mpsc::unbounded_channel();
        let (bus, _) = broadcast::channel(4096);
        let b2 = bus.clone();
        tokio::spawn(async move {
            while let Some(ev) = rx.recv().await {
                let _ = b2.send(ev);
            }
        });
        let approver = Arc::new(WebApprover {
            events: tx.clone(),
            pending: self.pending.clone(),
            wait_s: self.rt().cfg.permissions.wait_s,
        });
        let mut agent = self.rt().agent(tx, approver, &self.model, &self.mode);
        *agent.ctx.notebooks.lock().unwrap() = session::load_notebooks(id);
        apply_folders(&mut agent, &session::load_folders(id));
        if let Some(saved) = session::load(id) {
            agent.messages = saved.messages;
            if self.model.is_empty() && !saved.model.is_empty() {
                agent.set_model(&saved.model);
            }
        }
        let s = Arc::new(WebSession {
            cancel: agent.cancel.clone(),
            agent: Mutex::new(agent),
            bus,
        });
        g.insert(id.to_string(), s.clone());
        s
    }
}

#[derive(Deserialize)]
struct ChatReq {
    session: String,
    message: String,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    mode: Option<String>,
    #[serde(default)]
    prompt: Option<String>,
    /// notebooks (RAG) anexados; ausente = mantém os atuais
    #[serde(default)]
    notebooks: Option<Vec<String>>,
    /// botão Visão do chat: false = não analisa imagens nesta conversa
    #[serde(default)]
    vision: Option<bool>,
    /// pastas da conversa: [principal, extras...]
    #[serde(default)]
    folders: Option<Vec<String>>,
    /// Editar e reenviar: índice (0-based) entre as mensagens do usuário.
    /// A mensagem e tudo depois dela são descartados antes de rodar o novo texto.
    #[serde(default)]
    edit_user: Option<usize>,
}

/// Descarta a mensagem do usuário indicada (ordinal) e tudo que veio depois.
/// Devolve false se o ordinal não existe.
pub(crate) fn truncate_for_user_edit(
    messages: &mut Vec<crate::types::Message>,
    ordinal: usize,
) -> bool {
    if let Some((idx, _)) = messages
        .iter()
        .enumerate()
        .filter(|(_, m)| matches!(m.role, crate::types::Role::User))
        .nth(ordinal)
    {
        messages.truncate(idx);
        true
    } else {
        false
    }
}

/// Aplica as pastas da conversa ([principal, extras...]); ignora as que não existem. Devolve as que faltam.
fn apply_folders(a: &mut crate::agent::Agent, list: &[String]) -> Vec<String> {
    let mut missing = vec![];
    let mut ok: Vec<std::path::PathBuf> = vec![];
    for d in list.iter().map(|d| d.trim()).filter(|d| !d.is_empty()) {
        let p = std::path::PathBuf::from(crate::tools::shellexpand_home(d));
        if p.is_dir() {
            if !ok.contains(&p) {
                ok.push(p);
            }
        } else {
            missing.push(d.to_string());
        }
    }
    if ok.is_empty() {
        return missing;
    }
    let main = if list.first().map(|f| std::path::Path::new(&crate::tools::shellexpand_home(f.trim())).is_dir()).unwrap_or(false) {
        ok.remove(0)
    } else {
        a.ctx.folders.lock().unwrap().main.clone()
    };
    {
        let mut f = a.ctx.folders.lock().unwrap();
        f.main = main.clone();
        f.extra = ok.into_iter().filter(|p| p != &main).collect();
    }
    a.ctx.cwd = main;
    missing
}

fn folders_json(a: &crate::agent::Agent) -> Value {
    let f = a.ctx.folders.lock().unwrap().clone();
    json!({"main": f.main.display().to_string(), "extra": f.extra.iter().map(|p| p.display().to_string()).collect::<Vec<_>>(),
           "trusted": a.ctx.cfg.workspace.trusted_dirs})
}

fn save_folders_of(sid: &str, a: &crate::agent::Agent) {
    let f = a.ctx.folders.lock().unwrap().clone();
    let mut v = vec![f.main.display().to_string()];
    v.extend(f.extra.iter().map(|p| p.display().to_string()));
    session::save_folders(sid, &v);
}

async fn chat(
    State(app): State<App>,
    Json(req): Json<ChatReq>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let s = app.session(&req.session).await;
    let mut rx = s.bus.subscribe();
    let s2 = s.clone();
    let cwd = app.rt().cwd.clone();
    let sid = req.session.clone();
    tokio::spawn(async move {
        let mut a = s2.agent.lock().await;
        if let Some(m) = req.model.filter(|m| !m.is_empty() && *m != a.model_spec) {
            a.set_model(&m);
        }
        if let Some(m) = req.mode {
            *a.ctx.mode.lock().await = m;
        }
        if let Some(p) = req.prompt.filter(|p| !p.is_empty()) {
            a.prompt = Some(p);
        }
        if let Some(v) = req.vision {
            a.ctx.vision_off.store(!v, Ordering::Relaxed);
        }
        // pastas da conversa: as que vieram do navegador; senão, as gravadas em disco
        // (é assim que uma pasta adicionada com a conversa ocupada passa a valer no turno seguinte)
        let fl = match req.folders.filter(|f| !f.is_empty()) {
            Some(f) => Some(f),
            None => {
                let saved = session::load_folders(&sid);
                (!saved.is_empty()).then_some(saved)
            }
        };
        if let Some(fl) = fl {
            let missing = apply_folders(&mut a, &fl);
            if !missing.is_empty() {
                let _ = a.ctx.events.send(AgentEvent::Info {
                    message: format!("pasta não encontrada (disco desconectado?): {}", missing.join(", ")),
                });
            }
            // não apaga do disco uma pasta que só está indisponível agora (disco desconectado)
            if missing.is_empty() {
                save_folders_of(&sid, &a);
            }
        }
        // pastas logo depois de aplicar as do turno: se o agente mudar as pastas durante a resposta
        // (ferramenta folders) gravamos a nova lista; se não mudar, a lista em disco prevalece
        // (assim uma pasta adicionada com a conversa ocupada não é sobrescrita no fim do turno)
        let folders_start = a.ctx.folders.lock().unwrap().clone();
        if let Some(n) = req.notebooks {
            let n: Vec<String> = n.into_iter().filter(|i| crate::notebook::find(i).is_ok()).collect();
            session::save_notebooks(&sid, &n);
            *a.ctx.notebooks.lock().unwrap() = n;
        }
        if let Some(ord) = req.edit_user {
            if !truncate_for_user_edit(&mut a.messages, ord) {
                let _ = a.ctx.events.send(AgentEvent::Error {
                    message: "não encontrei a mensagem que você quer editar; recarregue a conversa."
                        .into(),
                });
                let _ = a.ctx.events.send(AgentEvent::Done);
                return;
            }
        }
        let outcome = a.run(&req.message).await;
        match &outcome {
            Ok(_) => {}
            Err(e) if format!("{e:#}").contains("interrompido") => {
                let _ = a.ctx.events.send(AgentEvent::Info {
                    message: "Resposta interrompida pelo usuário.".into(),
                });
            }
            Err(e) => {
                let _ = a.ctx.events.send(AgentEvent::Error {
                    message: format!("{e:#}"),
                });
            }
        }
        let used = a
            .endpoint
            .as_ref()
            .map(|e| format!("{}::{}", e.0.name, e.1))
            .unwrap_or_default();
        let _ = session::save(&sid, &a.ctx.cwd, &used, &a.messages);
        {
            let now = a.ctx.folders.lock().unwrap().clone();
            if now.main != folders_start.main || now.extra != folders_start.extra {
                save_folders_of(&sid, &a);
            }
        }
        let _ = &cwd;
        // o agente pode ter criado/anexado notebooks com notebook_add
        session::save_notebooks(&sid, &a.ctx.notebooks.lock().unwrap());
        // só avisa o navegador que terminou depois de gravar a conversa: ao recarregar a lista,
        // o título e a última resposta já estão no disco
        let _ = a.ctx.events.send(AgentEvent::Done);
    });
    let stream = async_stream::stream! {
        loop {
            match rx.recv().await {
                Ok(ev) => {
                    let done = matches!(ev, AgentEvent::Done);
                    yield Ok(Event::default().data(serde_json::to_string(&ev).unwrap_or_default()));
                    if done { break; }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => break,
            }
        }
    };
    Sse::new(stream).keep_alive(KeepAlive::default())
}

async fn answer(State(app): State<App>, Json(v): Json<Value>) -> impl IntoResponse {
    let id = v["id"].as_str().unwrap_or("").to_string();
    if let Some(tx) = app.pending.lock().await.remove(&id) {
        let _ = tx.send(v["value"].as_str().unwrap_or("").to_string());
    }
    Json(json!({"ok": true}))
}

async fn cancel(State(app): State<App>, Json(v): Json<Value>) -> impl IntoResponse {
    if let Some(s) = app
        .sessions
        .lock()
        .await
        .get(v["session"].as_str().unwrap_or(""))
    {
        s.cancel.store(true, Ordering::SeqCst);
    }
    Json(json!({"ok": true}))
}

async fn models(State(app): State<App>) -> impl IntoResponse {
    let rt = app.rt();
    let mut out = vec![];
    let live: Vec<String> = crate::gguf::live_states()
        .await
        .into_iter()
        .map(|s| s.model_id)
        .collect();
    for (name, r) in rt.router.list_all().await {
        if name == "gguf" {
            continue; // GGUFs vêm do catálogo abaixo
        }
        if let Ok(ms) = r {
            for m in ms {
                if m.kind.as_deref() == Some("embeddings") || m.kind.as_deref() == Some("embedding")
                {
                    continue;
                }
                out.push(json!({"spec": format!("{}::{}", name, m.id), "id": m.id, "provider": name, "device": m.device, "loaded": m.loaded, "remote": m.remote, "vision": m.vision, "size": m.size}));
            }
        }
    }
    for g in crate::gguf::scan(&rt.cfg) {
        out.push(json!({"spec": g.id, "id": g.id, "provider": "gguf (llama.cpp)", "device": "local", "loaded": live.contains(&g.id), "size": g.size, "vision": g.mmproj.is_some()}));
    }
    Json(json!({"default": app.model, "models": out}))
}

async fn resources(State(app): State<App>) -> impl IntoResponse {
    let r = &app.rt().resources;
    Json(json!({
        "cwd": app.rt().cwd.display().to_string(),
        "mode": app.mode,
        "skills": r.skills.iter().map(|s| json!({"name": s.name, "description": s.description, "origin": s.origin})).collect::<Vec<_>>(),
        "agents": r.agents.iter().map(|a| json!({"name": a.name, "description": a.description, "tools": a.tools})).collect::<Vec<_>>(),
        "commands": r.commands.iter().map(|c| json!({"name": c.name, "description": c.description})).collect::<Vec<_>>(),
        "plugins": r.plugins,
        "mcp": app.rt().mcp.clients.iter().map(|c| json!({"name": c.name, "tools": c.tools.len()})).collect::<Vec<_>>(),
        "mcp_errors": app.rt().mcp.errors.iter().map(|(n, e)| json!({"name": n, "error": e})).collect::<Vec<_>>(),
    }))
}

async fn system() -> impl IntoResponse {
    Json(serde_json::to_value(crate::sysmon::snapshot().await).unwrap_or_default())
}

async fn get_config(State(app): State<App>) -> impl IntoResponse {
    let c = crate::config::Config::load(&app.rt().cwd).unwrap_or_default();
    Json(json!({
        "language": c.language, "ui": c.ui, "system_prompt": c.system_prompt, "extra_instructions": c.extra_instructions,
        "roles": c.roles, "default_model": c.default_model, "permission_mode": c.permission_mode,
        "gauss8d": c.gauss8d,
        "uncensored": c.uncensored,
        "temperature": c.temperature, "context_window": c.context_window, "compact_at": c.compact_at, "max_loaded": c.models.max_loaded,
        "memory": crate::memory::read_global(),
        "browser": {"mode": c.browser.mode, "headless": c.browser.headless},
        "workspace": c.workspace, "launch_dir": app.rt().cwd.display().to_string(),
        "permissions": {"autonomo": c.permissions.autonomo, "wait_s": c.permissions.wait_s,
            "yolo_asks_system": c.permissions.yolo_asks_system, "allow": c.permissions.allow, "deny": c.permissions.deny},
        "prompts": crate::prompts::list(&app.rt().cwd).into_iter().map(|(n, d, _)| json!({"name": n, "description": d})).collect::<Vec<_>>(),
        "palettes": crate::docs::PALETTES.iter().map(|p| p.name).collect::<Vec<_>>(),
    }))
}

async fn set_config(State(app): State<App>, Json(v): Json<Value>) -> impl IntoResponse {
    let mut c = crate::config::Config::load(&app.rt().cwd).unwrap_or_default();
    let memory = v["memory"].as_str().map(String::from);
    if let Some(x) = v["language"].as_str() {
        c.language = x.into();
    }
    if let Ok(u) = serde_json::from_value(v["ui"].clone()) {
        c.ui = u;
    }
    if let Some(x) = v["system_prompt"].as_str() {
        c.system_prompt = x.into();
    }
    if let Some(x) = v["extra_instructions"].as_str() {
        c.extra_instructions = x.into();
    }
    if let Ok(r) = serde_json::from_value(v["roles"].clone()) {
        c.roles = r;
    }
    if let Some(x) = v["default_model"].as_str() {
        c.default_model = x.into();
    }
    if let Some(x) = v["permission_mode"].as_str() {
        c.permission_mode = x.into();
    }
    if let Some(x) = v["temperature"].as_f64() {
        c.temperature = x as f32;
    }
    if let Some(m) = v["browser"]["mode"].as_str() {
        c.browser.mode = m.into();
    }
    if let Some(h) = v["browser"]["headless"].as_bool() {
        c.browser.headless = h;
    }
    if let Some(x) = v["context_window"].as_u64() {
        c.context_window = x as usize;
    }
    if let Some(x) = v["compact_at"].as_f64() {
        c.compact_at = (x as f32).clamp(0.3, 0.9);
    }
    if let Some(x) = v["max_loaded"].as_u64() {
        c.models.max_loaded = x as usize;
    }
    if let Some(gv) = v.get("gauss8d") {
        let mut g = c.gauss8d.clone();
        if let Some(x) = gv["enabled"].as_bool() {
            g.enabled = x;
        }
        if let Some(x) = gv["base_url"].as_str() {
            g.base_url = x.to_string();
        }
        if let Some(x) = gv["api_key"].as_str() {
            g.api_key = x.to_string();
        }
        if let Some(x) = gv["model"].as_str() {
            g.model = x.to_string();
        }
        if let Some(x) = gv["context_length"].as_u64() {
            g.context_length = x as usize;
        }
        if let Some(x) = gv["presence_penalty"].as_f64() {
            g.presence_penalty = x as f32;
        }
        if let Some(x) = gv["engram"].as_str() {
            g.engram = x.to_string();
        }
        if let Some(x) = gv["auto_start"].as_bool() {
            g.auto_start = x;
        }
        if let Some(x) = gv["start_command"].as_str() {
            g.start_command = x.to_string();
        }
        if let Some(x) = gv["stop_command"].as_str() {
            g.stop_command = x.to_string();
        }
        g.normalize();
        c.gauss8d = g;
    }
    if let Some(uv) = v.get("uncensored") {
        let mut u = c.uncensored.clone();
        if let Some(x) = uv["enabled"].as_bool() {
            u.enabled = x;
        }
        if let Some(x) = uv["prompt"].as_str() {
            u.prompt = x.to_string();
        }
        if let Some(x) = uv["chat_model"].as_str() {
            u.chat_model = x.to_string();
        }
        if let Some(x) = uv["agent_model"].as_str() {
            u.agent_model = x.to_string();
        }
        if let Some(x) = uv["free_vram_on_switch"].as_bool() {
            u.free_vram_on_switch = x;
        }
        u.normalize();
        c.uncensored = u;
    }
    if let Ok(w) = serde_json::from_value::<crate::config::WorkspaceCfg>(v["workspace"].clone()) {
        let mut w = w;
        w.trusted_dirs = w.trusted_dirs.into_iter().map(|d| d.trim().trim_matches('"').to_string()).filter(|d| !d.is_empty()).collect();
        w.trusted_dirs.dedup();
        w.default_dir = w.default_dir.map(|d| d.trim().trim_matches('"').to_string()).filter(|d| !d.is_empty());
        c.workspace = w;
    }
    let pv = &v["permissions"];
    if let Ok(a) = serde_json::from_value(pv["autonomo"].clone()) {
        c.permissions.autonomo = a;
    }
    if let Some(x) = pv["wait_s"].as_u64() {
        c.permissions.wait_s = x;
    }
    if let Some(x) = pv["yolo_asks_system"].as_bool() {
        c.permissions.yolo_asks_system = x;
    }
    for (k, dst) in [("allow", &mut c.permissions.allow), ("deny", &mut c.permissions.deny)] {
        if let Some(arr) = pv[k].as_array() {
            *dst = arr.iter().filter_map(|x| x.as_str()).map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect();
        }
    }
    match c.save() {
        Ok(_) => {
            if let Some(m) = memory {
                if let Err(e) = crate::memory::write_global(&m) {
                    return Json(json!({"ok": false, "error": format!("config salva, mas não consegui gravar a memória: {e:#}")}));
                }
            }
            app.reload().await;
            Json(json!({"ok": true, "note": "salvo e aplicado"}))
        }
        Err(e) => Json(json!({"ok": false, "error": e.to_string()})),
    }
}

static G8D_STARTING: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
const G8D_START_WINDOW_SECS: u64 = 360;

fn g8d_starting_active() -> bool {
    let mut g = G8D_STARTING.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(t) = *g {
        if t.elapsed().as_secs() <= G8D_START_WINDOW_SECS {
            return true;
        }
        *g = None;
    }
    false
}

fn g8d_mark_starting() -> bool {
    let mut g = G8D_STARTING.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(t) = *g {
        if t.elapsed().as_secs() <= G8D_START_WINDOW_SECS {
            return false;
        }
    }
    *g = Some(std::time::Instant::now());
    true
}

fn g8d_clear_starting() {
    *G8D_STARTING.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

fn gauss8d_endpoint(g: &crate::config::Gauss8dCfg) -> crate::llm::Endpoint {
    crate::llm::Endpoint {
        name: "gauss8d".into(),
        base_url: g.base_url.clone(),
        api_key: crate::config::resolve_key(&Some(g.api_key.clone())),
        kind: "openai".into(),
        device: None,
    }
}

/// Substitui os placeholders do comando de start pelos valores configurados.
pub(crate) fn expand_gauss8d_command(template: &str, g: &crate::config::Gauss8dCfg) -> String {
    template
        .replace("{max_seq_len}", &g.context_length.to_string())
        .replace("{context_length}", &g.context_length.to_string())
        .replace("{engram}", &g.engram)
}

#[cfg(windows)]
fn spawn_shell_detached(cmd: &str) -> std::io::Result<()> {
    use std::os::windows::process::CommandExt;
    let mut c = ProcessCommand::new("cmd");
    c.raw_arg("/C")
        .raw_arg(cmd)
        .creation_flags(0x0800_0000)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
}

#[cfg(not(windows))]
fn spawn_shell_detached(cmd: &str) -> std::io::Result<()> {
    ProcessCommand::new("sh")
        .arg("-c")
        .arg(cmd)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
}

#[cfg(windows)]
fn run_shell_wait(cmd: &str) -> std::io::Result<std::process::Output> {
    use std::os::windows::process::CommandExt;
    let mut c = ProcessCommand::new("cmd");
    c.raw_arg("/C")
        .raw_arg(cmd)
        .creation_flags(0x0800_0000)
        .stdin(Stdio::null())
        .output()
}

#[cfg(not(windows))]
fn run_shell_wait(cmd: &str) -> std::io::Result<std::process::Output> {
    ProcessCommand::new("sh")
        .arg("-c")
        .arg(cmd)
        .stdin(Stdio::null())
        .output()
}

async fn maybe_autostart_gauss8d(cfg: crate::config::Config) {
    let g = cfg.gauss8d.clone();
    if !g.enabled || !g.auto_start || g.start_command.trim().is_empty() {
        return;
    }
    let ep = gauss8d_endpoint(&g);
    if ep.health().await.is_ok() {
        g8d_clear_starting();
        return;
    }
    if !g8d_mark_starting() {
        return;
    }
    let cmd = expand_gauss8d_command(&g.start_command, &g);
    match spawn_shell_detached(&cmd) {
        Ok(_) => crate::logging::log("gauss8d_autostart", json!({"started": true, "engram": g.engram})),
        Err(e) => {
            g8d_clear_starting();
            crate::logging::log("gauss8d_autostart", json!({"started": false, "error": e.to_string()}));
        }
    }
}

/// Situação do servidor invram-run do Gauss8D (usado pela seção Gauss8D em Ajustes).
async fn gauss8d_status(State(app): State<App>) -> impl IntoResponse {
    let cfg = crate::config::Config::load(&app.rt().cwd).unwrap_or_default();
    let g = cfg.gauss8d.clone();
    let ep = gauss8d_endpoint(&g);
    let (health, models) = tokio::join!(ep.health(), ep.list_models());
    if health.is_ok() {
        g8d_clear_starting();
    }
    let health_json = health.as_ref().ok().cloned();
    let models_json: Vec<String> = models
        .as_ref()
        .map(|v| v.iter().map(|m| m.id.clone()).collect())
        .unwrap_or_default();
    let error = health.as_ref().err().map(|e| format!("{e:#}"));
    Json(json!({
        "enabled": g.enabled,
        "base_url": g.base_url,
        "model": g.model,
        "context_length": g.context_length,
        "presence_penalty": g.presence_penalty,
        "engram": g.engram,
        "auto_start": g.auto_start,
        "starting": health.is_err() && g8d_starting_active(),
        "has_start_command": !g.start_command.trim().is_empty(),
        "reachable": health.is_ok(),
        "health": health_json,
        "models": models_json,
        "error": error,
    }))
}

async fn gauss8d_park(State(app): State<App>) -> impl IntoResponse {
    let cfg = crate::config::Config::load(&app.rt().cwd).unwrap_or_default();
    let g = cfg.gauss8d.clone();
    let ep = gauss8d_endpoint(&g);
    match ep.park_invram().await {
        Ok(v) => Json(json!({"ok": true, "result": v})),
        Err(e) => Json(json!({"ok": false, "error": format!("{e:#}")})),
    }
}

async fn gauss8d_start(State(app): State<App>) -> impl IntoResponse {
    let cfg = crate::config::Config::load(&app.rt().cwd).unwrap_or_default();
    let g = cfg.gauss8d.clone();
    if g.start_command.trim().is_empty() {
        return Json(json!({"ok": false, "error": "Configure o comando para iniciar o runner em Ajustes › Gauss8D."}));
    }
    let ep = gauss8d_endpoint(&g);
    if ep.health().await.is_ok() {
        g8d_clear_starting();
        return Json(json!({"ok": true, "message": "O runner já está rodando."}));
    }
    if !g8d_mark_starting() {
        return Json(json!({"ok": false, "error": "O runner já está sendo iniciado; aguarde alguns minutos."}));
    }
    let cmd = expand_gauss8d_command(&g.start_command, &g);
    match spawn_shell_detached(&cmd) {
        Ok(_) => {
            crate::logging::log("gauss8d_start", json!({"engram": g.engram, "max_seq_len": g.context_length}));
            Json(json!({"ok": true, "message": "Iniciando o runner… isso pode levar alguns minutos."}))
        }
        Err(e) => {
            g8d_clear_starting();
            Json(json!({"ok": false, "error": format!("Não consegui executar o comando de início: {e}")}))
        }
    }
}

async fn gauss8d_stop(State(app): State<App>) -> impl IntoResponse {
    let cfg = crate::config::Config::load(&app.rt().cwd).unwrap_or_default();
    let g = cfg.gauss8d.clone();
    if g.stop_command.trim().is_empty() {
        return Json(json!({"ok": false, "error": "Configure o comando para parar o runner em Ajustes › Gauss8D."}));
    }
    let cmd = expand_gauss8d_command(&g.stop_command, &g);
    let res = tokio::task::spawn_blocking(move || run_shell_wait(&cmd)).await;
    g8d_clear_starting();
    let ep = gauss8d_endpoint(&g);
    if !ep.health().await.is_ok() {
        crate::logging::log("gauss8d_stop", json!({"stopped": true}));
        return Json(json!({"ok": true, "message": "Runner parado."}));
    }
    match res {
        Ok(Ok(out)) => {
            if out.status.success() {
                Json(json!({"ok": false, "error": "O comando de parada foi executado, mas o runner ainda responde. Tente novamente."}))
            } else {
                let err = String::from_utf8_lossy(&out.stderr).trim().chars().take(500).collect::<String>();
                Json(json!({"ok": false, "error": format!("O comando de parada retornou erro: {err}")}))
            }
        }
        Ok(Err(e)) => Json(json!({"ok": false, "error": format!("Não consegui executar o comando de parada: {e}")})),
        Err(e) => Json(json!({"ok": false, "error": format!("Falha interna ao parar: {e}")})),
    }
}

// ---------------- pastas de modelos ----------------
fn model_dirs_status(cfg: &crate::config::Config) -> Value {
    let models = crate::gguf::scan(cfg);
    let count = |d: &std::path::Path| models.iter().filter(|m| m.path.starts_with(d)).count();
    let mut out = vec![];
    let conf_g: Vec<std::path::PathBuf> = cfg.models.gguf_dirs.iter().map(std::path::PathBuf::from).collect();
    for d in crate::gguf::default_gguf_dirs(cfg) {
        let configured = conf_g.iter().any(|c| c == &d);
        out.push(json!({"path": d.display().to_string(), "kind": "gguf", "configured": configured, "exists": d.is_dir(), "count": count(&d)}));
    }
    for d in &cfg.models.ollama_dirs {
        let p = std::path::PathBuf::from(d);
        out.push(json!({"path": d, "kind": "ollama", "configured": true, "exists": p.is_dir(), "ok_layout": p.join("manifests").exists(), "count": count(&p)}));
    }
    for d in crate::gguf::default_ollama_dirs(cfg) {
        if !cfg.models.ollama_dirs.iter().any(|c| std::path::PathBuf::from(c) == d) {
            out.push(json!({"path": d.display().to_string(), "kind": "ollama", "configured": false, "exists": true, "ok_layout": true, "count": count(&d)}));
        }
    }
    let missing: Vec<Value> = out.iter().filter(|x| x["configured"].as_bool() == Some(true) && x["exists"].as_bool() != Some(true)).map(|x| x["path"].clone()).collect();
    json!({"dirs": out, "missing": missing, "total": models.len(),
           "gguf_dirs": cfg.models.gguf_dirs, "ollama_dirs": cfg.models.ollama_dirs,
           "download_dir": cfg.models.download_dir, "llama_server": cfg.models.llama_server})
}

async fn model_dirs(State(app): State<App>) -> impl IntoResponse {
    let cfg = crate::config::Config::load(&app.rt().cwd).unwrap_or_default();
    Json(tokio::task::spawn_blocking(move || model_dirs_status(&cfg)).await.unwrap_or_default())
}

async fn model_dirs_set(State(app): State<App>, Json(v): Json<Value>) -> impl IntoResponse {
    let mut c = crate::config::Config::load(&app.rt().cwd).unwrap_or_default();
    let list = |k: &str| -> Option<Vec<String>> {
        v[k].as_array().map(|a| {
            let mut out: Vec<String> = vec![];
            for x in a.iter().filter_map(|x| x.as_str()) {
                let t = x.trim().trim_matches('"').trim_end_matches(['\\', '/']).to_string();
                let t = if t.len() == 2 && t.ends_with(':') { format!("{t}\\") } else { t };
                if !t.is_empty() && !out.contains(&t) {
                    out.push(t);
                }
            }
            out
        })
    };
    if let Some(g) = list("gguf_dirs") {
        c.models.gguf_dirs = g;
    }
    if let Some(o) = list("ollama_dirs") {
        c.models.ollama_dirs = o;
    }
    if v.get("download_dir").is_some() {
        c.models.download_dir = v["download_dir"].as_str().map(|x| x.trim().to_string()).filter(|x| !x.is_empty());
    }
    if v.get("llama_server").is_some() {
        c.models.llama_server = v["llama_server"].as_str().map(|x| x.trim().trim_matches('"').to_string()).filter(|x| !x.is_empty());
    }
    match c.save() {
        Ok(_) => {
            app.reload().await;
            let st = tokio::task::spawn_blocking(move || model_dirs_status(&c)).await.unwrap_or_default();
            Json(json!({"ok": true, "status": st}))
        }
        Err(e) => Json(json!({"ok": false, "error": e.to_string()})),
    }
}

/// Abre o seletor de pastas do sistema (o servidor roda na mesma máquina que o navegador).
async fn pick_folder(Json(v): Json<Value>) -> impl IntoResponse {
    let start = v["start"].as_str().unwrap_or("").replace('\'', "''");
    let title = v["title"].as_str().unwrap_or("Escolha a pasta").replace('\'', "''");
    let _ = (&start, &title);
    let res = tokio::task::spawn_blocking(move || -> Result<String, String> {
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            let ps = format!(
                "Add-Type -AssemblyName System.Windows.Forms; $f=New-Object System.Windows.Forms.FolderBrowserDialog; $f.Description='{title}'; $f.ShowNewFolderButton=$true; if('{start}' -ne '' -and (Test-Path '{start}')){{$f.SelectedPath='{start}'}}; $w=New-Object System.Windows.Forms.Form; $w.TopMost=$true; if($f.ShowDialog($w) -eq 'OK'){{[Console]::OutputEncoding=[Text.Encoding]::UTF8; $f.SelectedPath}}"
            );
            let o = std::process::Command::new("powershell")
                .args(["-NoProfile", "-STA", "-Command", &ps])
                .creation_flags(0x08000000)
                .output()
                .map_err(|e| e.to_string())?;
            let picked = String::from_utf8_lossy(&o.stdout).trim().to_string();
            if picked.is_empty() && !o.status.success() {
                // o seletor não abriu (sem área de trabalho, PowerShell bloqueado etc.):
                // devolve o erro em vez de fingir que o usuário cancelou
                let err = String::from_utf8_lossy(&o.stderr).trim().to_string();
                return Err(if err.is_empty() {
                    format!("PowerShell terminou com {}", o.status)
                } else {
                    err
                });
            }
            return Ok(picked);
        }
        #[cfg(target_os = "macos")]
        {
            let o = std::process::Command::new("osascript")
                .args(["-e", &format!("POSIX path of (choose folder with prompt \"{}\")", title.replace('"', ""))])
                .output()
                .map_err(|e| e.to_string())?;
            return Ok(String::from_utf8_lossy(&o.stdout).trim().to_string());
        }
        #[allow(unreachable_code)]
        {
            for (cmd, args) in [("zenity", vec!["--file-selection", "--directory"]), ("kdialog", vec!["--getexistingdirectory", "."])] {
                if let Ok(o) = std::process::Command::new(cmd).args(&args).output() {
                    return Ok(String::from_utf8_lossy(&o.stdout).trim().to_string());
                }
            }
            Err("nenhum seletor de pastas disponível (instale zenity) — digite o caminho".into())
        }
    })
    .await
    .unwrap_or_else(|e| Err(e.to_string()));
    match res {
        Ok(p) if !p.is_empty() => Json(json!({"ok": true, "path": p})),
        Ok(_) => Json(json!({"ok": false, "cancelled": true})),
        Err(e) => Json(json!({"ok": false, "error": format!("Não consegui abrir o seletor de pastas ({e}). Digite o caminho no campo abaixo.")})),
    }
}

#[derive(Deserialize)]
struct SidQ {
    session: String,
}

async fn session_folders(State(app): State<App>, axum::extract::Query(q): axum::extract::Query<SidQ>) -> impl IntoResponse {
    let s = app.session(&q.session).await;
    let saved = session::load_folders(&q.session);
    let busy = s.agent.try_lock().is_err();
    // pastas gravadas em disco valem como verdade (inclusive as adicionadas com a conversa ocupada)
    if !saved.is_empty() {
        return Json(json!({
            "main": saved[0],
            "extra": saved.iter().skip(1).collect::<Vec<_>>(),
            "trusted": app.rt().cfg.workspace.trusted_dirs,
            "busy": busy
        }));
    }
    // conversa trabalhando: responde com as pastas guardadas, sem esperar o agente
    let r = match s.agent.try_lock() {
        Ok(a) => Some(folders_json(&a)),
        Err(_) => None,
    };
    match r {
        Some(v) => Json(v),
        None => {
            Json(json!({"main": app.rt().cwd.display().to_string(), "extra": [],
                        "trusted": app.rt().cfg.workspace.trusted_dirs, "busy": true}))
        }
    }
}

async fn session_folders_set(State(app): State<App>, Json(v): Json<Value>) -> impl IntoResponse {
    let sid = v["session"].as_str().unwrap_or("").to_string();
    if sid.is_empty() {
        return Json(json!({"ok": false, "error": "sem sessão"}));
    }
    let list: Vec<String> = v["folders"]
        .as_array()
        .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
        .unwrap_or_default();
    let list: Vec<String> = list.into_iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
    if list.is_empty() {
        return Json(json!({"ok": false, "error": "nenhuma pasta informada"}));
    }

    // Resolve/validate paths up front so we can save even when the agent is busy.
    let mut missing: Vec<String> = vec![];
    let mut ok: Vec<std::path::PathBuf> = vec![];
    for d in &list {
        let p = std::path::PathBuf::from(crate::tools::shellexpand_home(d));
        if p.is_dir() {
            if !ok.contains(&p) { ok.push(p); }
        } else {
            missing.push(d.clone());
        }
    }
    if ok.is_empty() {
        return Json(json!({"ok": false, "error": "pasta não encontrada", "missing": missing}));
    }
    let main = if std::path::Path::new(&crate::tools::shellexpand_home(list.first().map(|s| s.as_str()).unwrap_or(""))).is_dir() {
        ok.remove(0)
    } else {
        ok[0].clone()
    };
    let extra: Vec<std::path::PathBuf> = ok.into_iter().filter(|p| p != &main).collect();
    let mut to_save: Vec<String> = vec![main.display().to_string()];
    to_save.extend(extra.iter().map(|p| p.display().to_string()));
    session::save_folders(&sid, &to_save);

    let s = app.session(&sid).await;
    let locked = s.agent.try_lock();
    match locked {
        Ok(mut a) => {
            {
                let mut f = a.ctx.folders.lock().unwrap();
                f.main = main.clone();
                f.extra = extra.clone();
            }
            a.ctx.cwd = main.clone();
            let mut r = folders_json(&a);
            r["ok"] = json!(true);
            r["missing"] = json!(missing);
            Json(r)
        }
        Err(_) => {
            // Saved to disk; chat() reapplies on next turn.
            Json(json!({
                "ok": true,
                "main": main.display().to_string(),
                "extra": extra.iter().map(|p| p.display().to_string()).collect::<Vec<_>>(),
                "trusted": app.rt().cfg.workspace.trusted_dirs,
                "missing": missing,
                "pending": true
            }))
        }
    }
}

/// Confere um caminho digitado: existe? é pasta? (normaliza ~ e barras)
async fn folder_check(Json(v): Json<Value>) -> impl IntoResponse {
    let raw = v["path"].as_str().unwrap_or("").trim().trim_matches('"').to_string();
    let p = std::path::PathBuf::from(crate::tools::shellexpand_home(&raw));
    Json(json!({"path": p.display().to_string(), "exists": p.exists(), "dir": p.is_dir(),
                "name": p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| p.display().to_string())}))
}

async fn ps(State(app): State<App>) -> impl IntoResponse {
    Json(serde_json::to_value(crate::modelctl::ps(&app.rt().cfg).await).unwrap_or_default())
}

async fn load_model(State(app): State<App>, Json(v): Json<Value>) -> impl IntoResponse {
    // carrega em segundo plano; a interface acompanha por /api/status
    let spec = v["model"].as_str().unwrap_or("").to_string();
    let ctx = v["ctx"].as_u64().map(|c| c as usize);
    let cfg = app.rt().cfg.clone();
    let off = offload_from(&v);
    let is_gguf = spec.starts_with("gguf:") || spec.ends_with(".gguf");
    let label = spec.clone();
    if !is_gguf {
        crate::gguf::set_loading(&label, -1.0, "carregando no servidor do provedor", None);
    }
    let lbl2 = label.clone();
    let h = tokio::spawn(async move {
        let r = crate::modelctl::load_offload(&cfg, &spec, ctx, &off, None).await;
        if !is_gguf {
            match r {
                Ok(_) => crate::gguf::clear_loading(&label),
                Err(e) => crate::gguf::set_loading(&label, 0.0, "erro", Some(format!("{e:#}"))),
            }
        }
        PROVIDER_LOADS.lock().unwrap().retain(|(k, _)| k != &label);
    });
    if !is_gguf {
        PROVIDER_LOADS.lock().unwrap().push((lbl2, h.abort_handle()));
    }
    Json(json!({"ok": true}))
}

/// {gpu_layers?: i32, cpu_moe?: i32, vram_margin_mb?: u32, vision?: "on"|"off"|"auto"}
fn offload_from(v: &Value) -> crate::modelctl::Offload {
    crate::modelctl::Offload {
        gpu_layers: v["gpu_layers"].as_i64().map(|x| x as i32),
        cpu_moe: v["cpu_moe"].as_i64().map(|x| x as i32),
        vram_margin_mb: v["vram_margin_mb"].as_u64().map(|x| x as u32),
        vision: v["vision"]
            .as_str()
            .and_then(|s| crate::modelctl::parse_vision(s).ok()),
    }
}

/// Grava GPU/RAM e visão no preset do modelo, sem carregar.
async fn model_options(State(app): State<App>, Json(v): Json<Value>) -> impl IntoResponse {
    let spec = v["model"].as_str().unwrap_or("");
    match offload_from(&v).save_for(&app.rt().cfg, spec) {
        Ok(id) => Json(json!({"ok": true, "message": format!("opções de {id} salvas; valem no próximo carregamento")})),
        Err(e) => Json(json!({"error": format!("{e:#}")})),
    }
}

/// Carregamentos em andamento no LM Studio/Ollama (cancelados abortando a requisição).
static PROVIDER_LOADS: std::sync::Mutex<Vec<(String, tokio::task::AbortHandle)>> =
    std::sync::Mutex::new(Vec::new());

async fn cancel_load(State(app): State<App>, Json(v): Json<Value>) -> impl IntoResponse {
    let model = v["model"].as_str().unwrap_or("").to_string();
    if model.is_empty() {
        return Json(json!({"ok": false, "error": "modelo não informado"}));
    }
    // GGUF (llama-server): o laço de carregamento mata o processo
    crate::gguf::request_cancel(&model);
    // provedores: aborta a requisição e pede para descarregar o que já tiver subido
    let mut aborted = false;
    {
        let mut g = PROVIDER_LOADS.lock().unwrap();
        g.retain(|(k, h)| {
            if k == &model {
                h.abort();
                aborted = true;
                false
            } else {
                true
            }
        });
    }
    if aborted {
        crate::gguf::clear_loading(&model);
        let cfg = app.rt().cfg.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
            let _ = crate::modelctl::unload(&cfg, &model).await;
        });
    }
    crate::logging::log("load", json!({"model": v["model"], "cancel_requested": true}));
    Json(json!({"ok": true}))
}

async fn status(State(app): State<App>) -> impl IntoResponse {
    let cfg = app.rt().cfg.clone();
    let (sys, ps) = tokio::join!(crate::sysmon::snapshot(), crate::modelctl::ps(&cfg));
    Json(json!({"system": sys, "loaded": ps, "loading": crate::gguf::loading_status()}))
}

async fn unload_model(State(app): State<App>, Json(v): Json<Value>) -> impl IntoResponse {
    match crate::modelctl::unload(&app.rt().cfg, v["model"].as_str().unwrap_or("all")).await {
        Ok(m) => Json(json!({"ok": true, "message": m})),
        Err(e) => Json(json!({"ok": false, "error": format!("{e:#}")})),
    }
}

async fn hub_search(
    axum::extract::Query(q): axum::extract::Query<HashMap<String, String>>,
) -> impl IntoResponse {
    match crate::hub::search_sorted(
        q.get("q").map(String::as_str).unwrap_or(""),
        40,
        q.get("sort").map(String::as_str).unwrap_or("downloads"),
    )
    .await
    {
        Ok(v) => Json(serde_json::to_value(v).unwrap_or_default()),
        Err(e) => Json(json!({"error": e.to_string()})),
    }
}

async fn hub_files(
    axum::extract::Query(q): axum::extract::Query<HashMap<String, String>>,
) -> impl IntoResponse {
    match crate::hub::files(q.get("repo").map(String::as_str).unwrap_or("")).await {
        Ok(v) => Json(serde_json::to_value(v).unwrap_or_default()),
        Err(e) => Json(json!({"error": e.to_string()})),
    }
}

async fn download(State(app): State<App>, Json(v): Json<Value>) -> impl IntoResponse {
    let id = uuid::Uuid::new_v4().simple().to_string()[..10].to_string();
    let repo = v["repo"].as_str().unwrap_or("").to_string();
    let file = v["file"].as_str().map(String::from);
    let via = v["via"].as_str().unwrap_or("hf").to_string();
    app.jobs.lock().await.push(Job {
        id: id.clone(),
        label: file.clone().unwrap_or_else(|| repo.clone()),
        status: "baixando".into(),
        ..Default::default()
    });
    let jobs = app.jobs.clone();
    let cfg = app.rt().cfg.clone();
    let jid = id.clone();
    tokio::spawn(async move {
        let j2 = jobs.clone();
        let jid2 = jid.clone();
        let progress = move |d: u64, t: u64, s: f64| {
            if let Ok(mut g) = j2.try_lock() {
                if let Some(j) = g.iter_mut().find(|j| j.id == jid2) {
                    j.done = d;
                    j.total = t;
                    j.speed = s;
                }
            }
        };
        let r = match (via.as_str(), &file) {
            ("ollama", _) => crate::hub::ollama_pull(&cfg, &repo, &progress).await,
            ("lmstudio", _) => crate::hub::lmstudio_download(&cfg, &repo, None, &progress).await,
            (_, Some(f)) => crate::hub::download_file(&cfg, &repo, f, &progress)
                .await
                .map(|_| ()),
            (_, None) => {
                async {
                    let files = crate::hub::files(&repo).await?;
                    for f in crate::hub::pick(&files, None, false)? {
                        crate::hub::download_file(&cfg, &repo, &f.path, &progress).await?;
                    }
                    Ok(())
                }
                .await
            }
        };
        let mut g = jobs.lock().await;
        if let Some(j) = g.iter_mut().find(|j| j.id == jid) {
            match r {
                Ok(_) => j.status = "concluído".into(),
                Err(e) => {
                    j.status = "erro".into();
                    j.error = Some(e.to_string());
                }
            }
        }
    });
    Json(json!({"job": id}))
}

async fn jobs(State(app): State<App>) -> impl IntoResponse {
    Json(serde_json::to_value(app.jobs.lock().await.clone()).unwrap_or_default())
}

async fn local_models(State(app): State<App>) -> impl IntoResponse {
    let sys = crate::sysmon::snapshot().await;
    let avail = sys.ram_available_mb + sys.vram_free_mb();
    // tudo o que a máquina tem (RAM + VRAM), menos ~2 GB para o sistema
    let total_mem = (sys.ram_total_mb + sys.vram_total_mb()).saturating_sub(2048);
    let out: Vec<Value> = crate::gguf::scan(&app.rt().cfg)
        .iter()
        .map(|m| {
            let cfg = app.rt().cfg.clone();
            let ctx = cfg.ctx_for(&m.id);
            let (w, kv) = crate::sysmon::estimate_gguf_mb(m, ctx);
            let p = cfg.preset_for(&m.id);
            let ngl = p.gpu_layers.unwrap_or(cfg.models.gpu_layers);
            let (gpu_mb, ram_mb) = crate::sysmon::estimate_split_mb(m, ctx, ngl, p.cpu_moe.unwrap_or(0));
            json!({"id": m.id, "size": m.size, "quant": m.quant(), "arch": m.meta.architecture, "ctx_max": m.meta.context_length,
                   "vision": m.mmproj.is_some(), "tools": m.meta.template_supports_tools, "need_mb": w + kv, "fits": w + kv <= avail, "fits_total": w + kv <= total_mem, "avail_mb": avail, "total_mem_mb": total_mem,
                   "fits_gpu": w + kv <= sys.vram_free_mb(),
                   "weights_mb": m.size.saturating_sub(m.meta.ple_bytes) / 1_048_576, "mmproj_mb": w.saturating_sub(m.size.saturating_sub(m.meta.ple_bytes) / 1_048_576), "kv_mb": kv,
                   "ple_mb": m.meta.ple_bytes / 1_048_576,
                   "blocks": m.meta.block_count, "moe": m.meta.expert_count.unwrap_or(0) > 1,
                   "gpu_layers": ngl, "cpu_moe": p.cpu_moe, "vram_margin_mb": p.vram_margin_mb,
                   "vision_mode": match p.vision { Some(true) => "on", Some(false) => "off", None => "auto" },
                   "split": {"gpu_mb": gpu_mb, "ram_mb": ram_mb}, "ctx": ctx, "caps": model_caps(m),
                   "vram_free_mb": sys.vram_free_mb(), "vram_total_mb": sys.vram_total_mb(), "ram_free_mb": sys.ram_available_mb})
        })
        .collect();
    Json(json!(out))
}

async fn upload(Json(v): Json<Value>) -> impl IntoResponse {
    use base64::Engine;
    let name = v["name"]
        .as_str()
        .unwrap_or("arquivo")
        .replace(['/', '\\', ':'], "_");
    let data = v["data"].as_str().unwrap_or("");
    let data = data.split_once(',').map(|x| x.1).unwrap_or(data);
    let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(data) else {
        return Json(json!({"error": "base64 inválido"}));
    };
    let dir = crate::config::iam_home().join("uploads");
    let _ = std::fs::create_dir_all(&dir);
    let p = dir.join(format!(
        "{}-{name}",
        &uuid::Uuid::new_v4().simple().to_string()[..6]
    ));
    match std::fs::write(&p, bytes) {
        Ok(_) => Json(json!({"path": p.display().to_string()})),
        Err(e) => Json(json!({"error": e.to_string()})),
    }
}

/// Serve arquivos gerados (imagens, svg, pdf, xlsx) para pré-visualização na UI.
/// Prévia de documento para o painel lateral: páginas como imagens + links de download.
async fn preview_doc(
    State(app): State<App>,
    axum::extract::Query(q): axum::extract::Query<HashMap<String, String>>,
) -> impl IntoResponse {
    let Some(p) = q.get("path") else {
        return Json(json!({"error": "falta path"}));
    };
    let rt = app.rt();
    let p = std::path::PathBuf::from(p);
    let p = if p.is_absolute() { p } else { rt.cwd.join(p) };
    let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if !crate::preview::DOC_EXTS.contains(&ext.as_str()) {
        return Json(json!({"error": format!("prévia não suporta .{ext}")}));
    }
    match crate::preview::render(&rt.cfg, &p, 1600).await {
        Ok(r) => {
            let u = |x: &std::path::Path| format!("/api/file?path={}", urlencoding::encode(&x.display().to_string()));
            Json(json!({
                "name": p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
                "path": p.display().to_string(), "kind": ext, "engine": r.engine,
                "pages": r.pages.iter().map(|x| u(x)).collect::<Vec<_>>(),
                "pdf": u(&r.pdf), "download": u(&p),
            }))
        }
        Err(e) => Json(json!({"error": format!("{e:#}"), "missing": e.to_string().contains("DEPENDÊNCIA AUSENTE"),
            "install": crate::deps::find("libreoffice").and_then(crate::deps::install_command), "os": crate::deps::os_description()})),
    }
}

async fn file(
    State(app): State<App>,
    axum::extract::Query(q): axum::extract::Query<HashMap<String, String>>,
) -> axum::response::Response {
    use axum::http::{header, StatusCode};
    let Some(p) = q.get("path") else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let p = std::path::PathBuf::from(p);
    let p = if p.is_absolute() {
        p
    } else {
        app.rt().cwd.join(p)
    };
    let Ok(canon) = std::fs::canonicalize(&p) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let allowed = [
        app.rt().cwd.clone(),
        crate::config::iam_home(),
        std::env::temp_dir(),
    ]
    .iter()
    .filter_map(|d| std::fs::canonicalize(d).ok())
    .any(|d| canon.starts_with(d));
    if !allowed {
        return StatusCode::FORBIDDEN.into_response();
    }
    let ext = canon
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let ct = match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        "pdf" => "application/pdf",
        "html" => "text/html; charset=utf-8",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        _ => "application/octet-stream",
    };
    match std::fs::read(&canon) {
        Ok(b) => ([(header::CONTENT_TYPE, ct)], b).into_response(),
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

static MCP_STARTING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

async fn connectors_list(State(app): State<App>) -> impl IntoResponse {
    let rt = app.rt();
    let installed: Vec<Value> = rt
        .resources
        .mcp
        .iter()
        .map(|(n, c)| {
            let live = rt.mcp.clients.iter().find(|x| &x.name == n).map(|x| x.tools.len());
            let err = rt.mcp.errors.iter().find(|(x, _)| x == n).map(|(_, e)| e.clone());
            let hint = err.as_deref().map(|e| explain_mcp_error(e, c.url.as_deref(), c.command.as_deref()));
            json!({"name": n, "url": c.url, "command": c.command, "disabled": c.disabled, "tools": live, "error": err,
                   "hint": hint, "needs_login": err.as_deref().map(|e| e.contains("exige login") || e.contains("401")).unwrap_or(false),
                   "logged_in": crate::connectors::load_token(n).is_some()})
        })
        .collect();
    let catalog: Vec<Value> = crate::connectors::CATALOG
        .iter()
        .map(|(n, u, d)| json!({"name": n, "url": u, "description": d}))
        .collect();
    Json(json!({"installed": installed, "catalog": catalog,
                "connecting": MCP_STARTING.load(std::sync::atomic::Ordering::SeqCst)}))
}

/// Traduz o erro de conexão de um MCP em algo que o usuário consegue resolver.
fn explain_mcp_error(e: &str, url: Option<&str>, cmd: Option<&str>) -> String {
    let low = e.to_lowercase();
    if low.contains("exige login") || low.contains("401") || low.contains("unauthorized") {
        return "precisa entrar na sua conta: clique em Entrar".into();
    }
    if low.contains("builder error") || low.contains("relative url") || low.contains("invalid url") {
        let u = url.unwrap_or("");
        if u.contains("${") || u.contains('$') {
            return format!("a URL usa uma variável não definida ({u}). Defina a variável de ambiente ou edite o mcp.json");
        }
        return format!("URL inválida ou vazia ({u}). Edite o mcp.json ou remova este conector");
    }
    if low.contains("program not found") || low.contains("não encontrado") || low.contains("cannot find the file") || low.contains("no such file") {
        let c = cmd.unwrap_or("").to_lowercase();
        let how = match c.as_str() {
            "bun" | "bunx" => "instale o Bun: powershell -c \"irm bun.sh/install.ps1 | iex\" (Linux: curl -fsSL https://bun.sh/install | bash)",
            "uvx" | "uv" => "instale o uv: winget install astral-sh.uv (Linux: curl -LsSf https://astral.sh/uv/install.sh | sh)",
            "npx" | "node" | "npm" => "instale o Node.js: winget install OpenJS.NodeJS.LTS",
            "docker" => "instale e abra o Docker Desktop",
            "python" | "python3" | "pip" => "instale o Python: winget install Python.Python.3.12",
            _ => "instale o programa ou ajuste o comando no mcp.json",
        };
        return format!("o programa '{}' não está instalado: {how}. Depois clique em Reconectar", cmd.unwrap_or(""));
    }
    if low.contains("mcp http") || low.contains("404") {
        return "o endereço não respondeu como servidor MCP: o serviço pode ter mudado de URL ou exigir outro caminho. Confira a documentação dele ou desative".into();
    }
    if low.contains("tempo esgotado") || low.contains("timed out") {
        return "o servidor demorou demais para responder; clique em Reconectar".into();
    }
    if low.contains("dns") || low.contains("connect") {
        return "não consegui conectar ao endereço (sem internet, VPN ou servidor fora do ar)".into();
    }
    String::new()
}

/// Reconecta um servidor MCP sem reiniciar o iam serve.
async fn reconnect_mcp(app: &App, name: &str) -> Result<usize, String> {
    let rt = app.rt();
    let cfg = crate::config::Config::load(&rt.cwd).map_err(|e| e.to_string())?;
    let res = crate::resources::Resources::load(&cfg, &rt.cwd);
    let sc = res.mcp.get(name).cloned();
    let result = match &sc {
        Some(c) if !c.disabled => match tokio::time::timeout(
            std::time::Duration::from_secs(60),
            crate::mcp::McpClient::connect(name, c),
        )
        .await
        {
            Ok(Ok(cl)) => Ok(cl),
            Ok(Err(e)) => Err(e.to_string()),
            Err(_) => Err("tempo esgotado ao conectar".into()),
        },
        Some(_) => Err("desativado".into()),
        None => Err("conector não encontrado".into()),
    };
    let mut r = app.rt();
    let mut clients: Vec<_> = r.mcp.clients.iter().filter(|c| c.name != name).cloned().collect();
    let mut errors: Vec<_> = r.mcp.errors.iter().filter(|(n, _)| n != name).cloned().collect();
    let out = match result {
        Ok(cl) => {
            let n = cl.tools.len();
            clients.push(Arc::new(cl));
            Ok(n)
        }
        Err(e) => {
            if e != "desativado" {
                errors.push((name.to_string(), e.clone()));
            }
            Err(e)
        }
    };
    r.mcp.clients = Arc::new(clients);
    r.mcp.errors = Arc::new(errors);
    r.resources = Arc::new(res);
    r.cfg = Arc::new(cfg);
    *app.rt_lock.write().unwrap() = r;
    // Remove sessões em memória para que o próximo uso recrie o Agent com o novo MCP/runtime
    app.sessions.lock().await.clear();
    out
}

/// {name, action: login | reconnect | enable | disable}
async fn connector_action(State(app): State<App>, Json(v): Json<Value>) -> Json<Value> {
    let name = v["name"].as_str().unwrap_or("").to_string();
    match v["action"].as_str().unwrap_or("") {
        "login" => {
            let url = app.rt().resources.mcp.get(&name).and_then(|c| c.url.clone());
            let Some(url) = url else {
                return Json(json!({"error": "este conector não tem URL (é local)"}));
            };
            let app2 = app.clone();
            tokio::spawn(async move {
                match crate::connectors::login(&name, &url).await {
                    Ok(()) => {
                        let _ = reconnect_mcp(&app2, &name).await;
                    }
                    Err(e) => crate::logging::error(&format!("login {name}"), &e),
                }
            });
            Json(json!({"ok": true, "message": "o navegador vai abrir para você entrar; ao terminar o conector reconecta sozinho"}))
        }
        "reconnect" => match reconnect_mcp(&app, &name).await {
            Ok(n) => Json(json!({"ok": true, "message": format!("{name}: {n} ferramentas")})),
            Err(e) => Json(json!({"error": format!("{name}: {e}")})),
        },
        a @ ("enable" | "disable") => {
            let r: anyhow::Result<()> = (|| {
                let mut c = crate::config::Config::load_global()?;
                c.mcp_disabled.retain(|x| x != &name);
                if a == "disable" {
                    c.mcp_disabled.push(name.clone());
                }
                c.save()?;
                // se estiver no ~/.iam/mcp.json, acompanha a flag de lá também
                let _ = crate::cli::toggle_mcp_quiet(&name, a == "disable");
                Ok(())
            })();
            if let Err(e) = r {
                return Json(json!({"error": format!("{e:#}")}));
            }
            let r = reconnect_mcp(&app, &name).await;
            Json(json!({"ok": true, "message": match (a, r) {
                ("disable", _) => format!("{name} desativado. Conversas em memória foram reiniciadas; o histórico antigo ainda consome contexto — use /compact ou /clear se o contexto estiver cheio."),
                (_, Ok(n)) => format!("{name} ativado: {n} ferramentas. Conversas em memória foram reiniciadas."),
                (_, Err(e)) => format!("{name} ativado, mas não conectou: {e}"),
            }}))
        }
        _ => Json(json!({"error": "ação desconhecida"})),
    }
}

async fn connectors_add(Json(v): Json<Value>) -> impl IntoResponse {
    let name = v["name"].as_str().unwrap_or("").to_string();
    tokio::spawn(async move {
        let r = crate::connectors::run(
            &crate::config::Config::default(),
            Some(crate::connectors::ConnCmd::Add {
                name_or_url: name.clone(),
                name: None,
                no_login: false,
            }),
        )
        .await;
        if let Err(e) = r {
            crate::logging::error(&format!("conector {name}"), &e);
        }
    });
    Json(
        json!({"ok": true, "note": "o navegador vai abrir para você autorizar; depois reinicie o iam serve para carregar as ferramentas"}),
    )
}

async fn sessions() -> impl IntoResponse {
    Json(
        session::list()
            .iter()
            .take(100)
            .map(|s| json!({"id": s.id, "title": s.title, "updated": s.updated, "model": s.model}))
            .collect::<Vec<_>>(),
    )
}

async fn delete_session(State(app): State<App>, Path(id): Path<String>) -> impl IntoResponse {
    app.sessions.lock().await.remove(&id);
    let _ = std::fs::remove_file(
        session::sessions_dir().join(format!("{}.json", crate::mcp::sanitize(&id))),
    );
    Json(json!({"ok": true}))
}

async fn rename_session(Path(id): Path<String>, Json(v): Json<Value>) -> impl IntoResponse {
    let p = session::sessions_dir().join(format!("{}.json", crate::mcp::sanitize(&id)));
    let mut s: Value = std::fs::read_to_string(&p)
        .ok()
        .and_then(|x| serde_json::from_str(&x).ok())
        .unwrap_or_default();
    if s.is_null() {
        return Json(json!({"ok": false}));
    }
    s["title"] = json!(v["title"].as_str().unwrap_or(""));
    let _ = std::fs::write(&p, s.to_string());
    Json(json!({"ok": true}))
}

async fn get_session(Path(id): Path<String>) -> impl IntoResponse {
    match session::load(&id) {
        Some(s) => Json(json!({"id": s.id, "title": s.title, "model": s.model, "messages": s.messages, "notebooks": session::load_notebooks(&id)})),
        None => Json(json!({"id": id, "title": "", "messages": [], "notebooks": session::load_notebooks(&id)})),
    }
}

// ---------------- modelos: capacidades e opções (painel estilo LM Studio)

/// Categorias do modelo para os ícones da interface.
fn model_caps(m: &crate::gguf::GgufModel) -> Value {
    let name = m.path.display().to_string().to_lowercase();
    let unc = ["uncensored", "abliterat", "heretic", "aggressive", "decensored", "unfiltered", "nsfw", "unaligned"]
        .iter()
        .find(|k| name.contains(*k))
        .map(|s| s.to_string());
    json!({
        "vision": m.mmproj.is_some(),
        "tools": m.meta.template_supports_tools,
        "thinking": m.meta.thinking,
        "moe": m.meta.expert_count.filter(|n| *n > 1).map(|n| json!({"experts": n, "used": m.meta.expert_used_count})),
        "mtp": m.meta.mtp_layers.map(|n| json!(n)).or_else(|| name.contains("mtp").then(|| json!(true))),
        "uncensored": unc,
        "embedding": m.meta.is_embedding || name.contains("embed"),
    })
}

async fn model_info(State(app): State<App>, Query(q): Query<HashMap<String, String>>) -> Json<Value> {
    let cfg = app.rt().cfg.clone();
    let id = q.get("id").cloned().unwrap_or_default();
    let m = match crate::gguf::find(&cfg, &id) {
        Ok(m) => m,
        Err(e) => return Json(json!({"error": format!("{e:#}")})),
    };
    let fresh = crate::gguf::read_meta(&m.path).unwrap_or_default();
    let p = cfg.preset_for(&m.id);
    Json(json!({
        "id": m.id, "path": m.path, "file": m.path.file_name().map(|f| f.to_string_lossy().to_string()),
        "size": m.size, "quant": m.quant(), "arch": m.meta.architecture, "name": m.meta.name,
        "size_label": m.meta.size_label, "ctx_max": m.meta.context_length, "blocks": m.meta.block_count,
        "experts": m.meta.expert_count, "experts_used": m.meta.expert_used_count, "mtp_layers": m.meta.mtp_layers,
        "mmproj": m.mmproj, "caps": model_caps(&m), "chat_template": fresh.chat_template,
        "preset": p, "preset_pattern": p.pattern,
        "defaults": {"context_window": cfg.context_window, "temperature": cfg.temperature, "gpu_layers": cfg.models.gpu_layers,
                     "parallel": cfg.models.parallel, "max_tokens": 8192},
        "cpu_threads": std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4),
    }))
}

/// {model, set: {campo: valor | null}} — grava no preset do modelo (null remove o campo).
async fn model_preset_set(State(app): State<App>, Json(v): Json<Value>) -> Json<Value> {
    let spec = v["model"].as_str().unwrap_or("").to_string();
    let r: anyhow::Result<crate::config::ModelPreset> = (|| {
        let cfg = app.rt().cfg.clone();
        let id = crate::gguf::find(&cfg, &spec).map(|m| m.id).unwrap_or(spec.clone());
        let mut disk = crate::config::Config::load_global()?;
        let mut err = None;
        disk.update_preset_for(&id, |p| {
            let mut t = match toml::Value::try_from(&*p) {
                Ok(t) => t,
                Err(e) => {
                    err = Some(e.to_string());
                    return;
                }
            };
            let tab = t.as_table_mut().unwrap();
            for (k, val) in v["set"].as_object().cloned().unwrap_or_default() {
                if k == "match" {
                    continue;
                }
                let empty = val.is_null() || val.as_str().map(|s| s.is_empty()).unwrap_or(false);
                if empty {
                    tab.remove(&k);
                } else if let Ok(tv) = toml::Value::try_from(&val) {
                    tab.insert(k, tv);
                }
            }
            match t.try_into::<crate::config::ModelPreset>() {
                Ok(np) => *p = np,
                Err(e) => err = Some(e.to_string()),
            }
        });
        if let Some(e) = err {
            anyhow::bail!("valor inválido: {e}");
        }
        disk.save()?;
        Ok(disk.preset_for(&id))
    })();
    match r {
        Ok(p) => Json(json!({"ok": true, "preset": p, "message": "opções salvas; as de carregamento valem no próximo carregamento"})),
        Err(e) => Json(json!({"error": format!("{e:#}")})),
    }
}

// ---------------- notebooks (RAG)

fn nb_json(m: &crate::notebook::NbMeta) -> Value {
    let chunks: usize = m.sources.iter().map(|s| s.chunks).sum();
    let embedded = m.sources.iter().filter(|s| s.dim > 0).count();
    json!({"id": m.id, "name": m.name, "created": m.created, "description": m.description,
           "sources": m.sources, "chunks": chunks, "embedded": embedded})
}

async fn nb_list() -> Json<Value> {
    Json(json!(crate::notebook::list().iter().map(nb_json).collect::<Vec<_>>()))
}

async fn nb_create(Json(v): Json<Value>) -> Json<Value> {
    match crate::notebook::create(v["name"].as_str().unwrap_or("")) {
        Ok(m) => Json(nb_json(&m)),
        Err(e) => Json(json!({"error": format!("{e:#}")})),
    }
}

async fn nb_get(Path(id): Path<String>) -> Json<Value> {
    match crate::notebook::find(&id) {
        Ok(m) => {
            let mut v = nb_json(&m);
            v["embedding_model"] = json!(crate::config::Config::load_global().ok().and_then(|c| c.roles.embedding));
            v["embed_status"] = json!(embed_status(&m.id));
            v["ocr"] = json!(crate::notebook::ocr_progress(&m.id).map(|(s, d, t)| json!({"source": s, "done": d, "total": t})));
            Json(v)
        }
        Err(e) => Json(json!({"error": format!("{e:#}")})),
    }
}

async fn nb_delete(Path(id): Path<String>) -> Json<Value> {
    match crate::notebook::delete(&id) {
        Ok(n) => Json(json!({"ok": true, "message": format!("notebook {n} apagado")})),
        Err(e) => Json(json!({"error": format!("{e:#}")})),
    }
}

/// {rename?} | {source, enabled} | {remove_source} | {text, name} | {paths: [...]}
async fn nb_update(State(app): State<App>, Path(id): Path<String>, Json(v): Json<Value>) -> Json<Value> {
    let r: anyhow::Result<crate::notebook::NbMeta> = async {
        if let Some(n) = v["rename"].as_str() {
            return crate::notebook::rename(&id, n);
        }
        if let Some(s) = v["remove_source"].as_str() {
            return crate::notebook::remove_source(&id, s);
        }
        if let (Some(s), Some(on)) = (v["source"].as_str(), v["enabled"].as_bool()) {
            return crate::notebook::set_enabled(&id, s, on);
        }
        if let Some(t) = v["text"].as_str() {
            crate::notebook::add_text(&id, v["name"].as_str().unwrap_or("texto colado"), t).await?;
        }
        if let Some(ps) = v["paths"].as_array() {
            let s = app.session("__notebooks").await;
            let a = s.agent.lock().await;
            for p in ps.iter().filter_map(|p| p.as_str()) {
                crate::notebook::add_file(&id, std::path::Path::new(p), None, Some(&a.ctx)).await?;
            }
        }
        crate::notebook::find(&id)
    }
    .await;
    match r {
        Ok(m) => {
            spawn_embed(&app, &m.id);
            Json(nb_json(&m))
        }
        Err(e) => Json(json!({"error": format!("{e:#}")})),
    }
}

/// Upload: {files: [{name, data (base64)}]}
async fn nb_upload(State(app): State<App>, Path(id): Path<String>, Json(v): Json<Value>) -> Json<Value> {
    use base64::Engine;
    let tmp = std::env::temp_dir().join(format!("iam-up-{}", uuid::Uuid::new_v4().simple()));
    let _ = std::fs::create_dir_all(&tmp);
    let s = app.session("__notebooks").await;
    let a = s.agent.lock().await;
    let mut added = vec![];
    let mut errors = vec![];
    for f in v["files"].as_array().cloned().unwrap_or_default() {
        let name = f["name"].as_str().unwrap_or("arquivo").to_string();
        let data = f["data"].as_str().unwrap_or("");
        let data = data.split_once("base64,").map(|x| x.1).unwrap_or(data);
        let r: anyhow::Result<crate::notebook::Source> = async {
            let bytes = base64::engine::general_purpose::STANDARD.decode(data.trim())?;
            // mantém a extensão (é ela que escolhe o leitor)
            let pth = std::path::Path::new(&name);
            let stem = pth.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "arquivo".into());
            let ext = pth.extension().map(|e| format!(".{}", e.to_string_lossy().to_lowercase())).unwrap_or_default();
            let p = tmp.join(format!("{}{ext}", crate::mcp::sanitize(&stem)));
            std::fs::write(&p, bytes)?;
            crate::notebook::add_file(&id, &p, Some(&name), Some(&a.ctx)).await
        }
        .await;
        match r {
            Ok(s) => added.push(s),
            Err(e) => errors.push(format!("{name}: {e:#}")),
        }
    }
    let _ = std::fs::remove_dir_all(&tmp);
    drop(a);
    spawn_embed(&app, &id);
    match crate::notebook::find(&id) {
        Ok(m) => Json(json!({"notebook": nb_json(&m), "added": added, "errors": errors})),
        Err(e) => Json(json!({"error": format!("{e:#}")})),
    }
}

fn embed_jobs() -> &'static std::sync::Mutex<HashMap<String, (usize, usize, Option<String>)>> {
    static J: std::sync::OnceLock<std::sync::Mutex<HashMap<String, (usize, usize, Option<String>)>>> =
        std::sync::OnceLock::new();
    J.get_or_init(Default::default)
}

fn embed_status(id: &str) -> Value {
    match embed_jobs().lock().unwrap().get(id) {
        Some((d, t, e)) => json!({"done": d, "total": t, "error": e, "running": e.is_none() && d < t}),
        None => json!(null),
    }
}

/// Calcula os embeddings em segundo plano (se houver modelo de embedding definido).
fn spawn_embed(app: &App, id: &str) {
    let rt = app.rt();
    if rt.cfg.roles.embedding.is_none() {
        return;
    }
    {
        let mut j = embed_jobs().lock().unwrap();
        if let Some((d, t, None)) = j.get(id) {
            if d < t {
                return; // já rodando
            }
        }
        j.insert(id.to_string(), (0, 1, None));
    }
    let id = id.to_string();
    tokio::spawn(async move {
        let router = rt.router.clone();
        let id2 = id.clone();
        let r = crate::notebook::embed_pending(&rt.cfg, &router, &id, move |d, t| {
            embed_jobs().lock().unwrap().insert(id2.clone(), (d, t, None));
        })
        .await;
        let mut j = embed_jobs().lock().unwrap();
        match r {
            Ok(_) => {
                j.insert(id.clone(), (1, 1, None));
            }
            Err(e) => {
                j.insert(id.clone(), (0, 1, Some(format!("{e:#}"))));
            }
        }
    });
}

async fn nb_embed(State(app): State<App>, Path(id): Path<String>) -> Json<Value> {
    spawn_embed(&app, &id);
    Json(json!({"ok": true, "status": embed_status(&id)}))
}

async fn nb_search(State(app): State<App>, Path(id): Path<String>, Json(v): Json<Value>) -> Json<Value> {
    let rt = app.rt();
    let router = rt.router.clone();
    match crate::notebook::search(&rt.cfg, Some(&router), &[id], v["query"].as_str().unwrap_or(""), 8).await {
        Ok(h) => Json(json!({"hits": h})),
        Err(e) => Json(json!({"error": format!("{e:#}")})),
    }
}

/// Contexto da conversa: {session, model?, action: report|clear|compact|set, ctx?}
async fn context_api(State(app): State<App>, Json(v): Json<Value>) -> Json<Value> {
    let sid = v["session"].as_str().unwrap_or("").to_string();
    let s = app.session(&sid).await;
    let Ok(mut a) = s.agent.try_lock() else {
        return Json(json!({"error": "o agente está respondendo; aguarde ou interrompa antes"}));
    };
    if let Some(m) = v["model"].as_str().filter(|m| !m.is_empty() && *m != a.model_spec) {
        a.set_model(m);
    }
    let mut msg = String::new();
    match v["action"].as_str().unwrap_or("report") {
        "clear" => {
            a.reset();
            let _ = session::save(&sid, &app.rt().cwd, "", &a.messages);
            msg = "contexto limpo".into();
        }
        "compact" => match a.compact(true).await {
            Ok(true) => {
                let _ = session::save(&sid, &app.rt().cwd, "", &a.messages);
                msg = "histórico compactado".into()
            }
            Ok(false) => msg = "nada para compactar".into(),
            Err(e) => return Json(json!({"error": format!("{e:#}")})),
        },
        "set" => match a.set_context(v["ctx"].as_u64().unwrap_or(0) as usize).await {
            Ok(m) => msg = m,
            Err(e) => return Json(json!({"error": format!("{e:#}")})),
        },
        _ => {}
    }
    Json(json!({"report": a.context_report(), "message": msg, "model": a.model_id()}))
}

async fn command(State(app): State<App>, Json(v): Json<Value>) -> impl IntoResponse {
    // expande /comando e /skill como no terminal
    let text = v["text"].as_str().unwrap_or("");
    let Some(cmd) = text.strip_prefix('/') else {
        return Json(json!({"text": text}));
    };
    let (name, args) = cmd
        .split_once(' ')
        .map(|(a, b)| (a, b.trim()))
        .unwrap_or((cmd, ""));
    if let Some(c) = app.rt().resources.command(name) {
        return Json(json!({"text": c.body.replace("$ARGUMENTS", args)}));
    }
    if let Some(s) = app.rt().resources.skill(name) {
        return Json(
            json!({"text": format!("Use a skill '{}' (chame a ferramenta skill primeiro). {}", s.name, args)}),
        );
    }
    Json(json!({"text": text}))
}

pub async fn serve(
    rt: Runtime,
    addr: &str,
    with_link: bool,
    open: bool,
    model: String,
    mode: String,
    with_mcp: bool,
) -> Result<()> {
    let app = App {
        rt_lock: Arc::new(std::sync::RwLock::new(rt.clone())),
        jobs: Default::default(),
        sessions: Default::default(),
        pending: Default::default(),
        model,
        mode,
    };
    if with_mcp {
        MCP_STARTING.store(true, std::sync::atomic::Ordering::SeqCst);
        let app2 = app.clone();
        tokio::spawn(async move {
            let res = app2.rt().resources.clone();
            let m = crate::mcp::McpManager::start(&res.mcp).await;
            let mut r = app2.rt();
            r.mcp = m;
            *app2.rt_lock.write().unwrap() = r;
            app2.sessions.lock().await.retain(|_, s| s.agent.try_lock().is_err());
            MCP_STARTING.store(false, std::sync::atomic::Ordering::SeqCst);
        });
    }
    let cfg_auto = (*rt.cfg).clone();
    tokio::spawn(async move { maybe_autostart_gauss8d(cfg_auto).await; });
    let mut router = axum::Router::new()
        .route("/", get(|| async { Html(UI) }))
        .route("/assets/marked.js", get(|| async { js(MARKED) }))
        .route("/assets/purify.js", get(|| async { js(PURIFY) }))
        .route("/assets/highlight.js", get(|| async { js(HLJS) }))
        .route("/api/connectors", get(connectors_list).post(connectors_add))
        .route("/api/connectors/action", post(connector_action))
        .route("/api/chat", post(chat))
        .route("/api/answer", post(answer))
        .route("/api/cancel", post(cancel))
        .route("/api/models", get(models))
        .route("/api/resources", get(resources))
        .route("/api/sessions", get(sessions))
        .route(
            "/api/session/:id",
            get(get_session).delete(delete_session).post(rename_session),
        )
        .route("/api/command", post(command))
        .route("/api/context", post(context_api))
        .route("/api/system", get(system))
        .route("/api/config", get(get_config).post(set_config))
        .route("/api/gauss8d/status", get(gauss8d_status))
        .route("/api/gauss8d/park", post(gauss8d_park))
        .route("/api/gauss8d/start", post(gauss8d_start))
        .route("/api/gauss8d/stop", post(gauss8d_stop))
        .route("/api/ps", get(ps))
        .route("/api/status", get(status))
        .route("/api/models/load", post(load_model))
        .route("/api/models/options", post(model_options))
        .route("/api/models/info", get(model_info))
        .route("/api/models/preset", post(model_preset_set))
        .route("/api/notebooks", get(nb_list).post(nb_create))
        .route("/api/notebooks/:id", get(nb_get).delete(nb_delete).post(nb_update))
        .route("/api/notebooks/:id/files", post(nb_upload))
        .route("/api/notebooks/:id/embed", post(nb_embed))
        .route("/api/notebooks/:id/search", post(nb_search))
        .route("/api/ocr", get(|State(app): State<App>| async move {
            Json(json!({"text": crate::ocr::status(&app.rt().cfg)}))
        }).post(|| async {
            match crate::ocr::install().await {
                Ok(m) => Json(json!({"ok": true, "message": m})),
                Err(e) => Json(json!({"error": format!("{e:#}")})),
            }
        }))
        .route(
            "/api/browser/status",
            get(|State(app): State<App>| async move {
                Json(json!({"text": crate::tools::browser::status(&app.rt().cfg).await}))
            }),
        )
        .route("/api/models/cancel", post(cancel_load))
        .route("/api/models/unload", post(unload_model))
        .route("/api/models/local", get(local_models))
        .route("/api/models/dirs", get(model_dirs).post(model_dirs_set))
        .route("/api/pick_folder", post(pick_folder))
        .route("/api/session/folders", get(session_folders).post(session_folders_set))
        .route("/api/folders/check", post(folder_check))
        .route("/api/models/download", post(download))
        .route("/api/jobs", get(jobs))
        .route("/api/hub/search", get(hub_search))
        .route("/api/hub/files", get(hub_files))
        .route("/api/upload", post(upload))
        .route("/api/file", get(file))
        .route("/api/preview", get(preview_doc))
        .layer(axum::extract::DefaultBodyLimit::max(64 * 1024 * 1024))
        .with_state(app);
    if with_link {
        let mut cfg = (*rt.cfg).clone();
        if cfg.link.token.is_none() {
            cfg.link.token = Some(crate::link::new_token());
            cfg.save()?;
        }
        let st = crate::link::LinkState {
            router: crate::link::local_router(&cfg),
            token: cfg.link.token.clone(),
            device: crate::link::device_name(&cfg),
        };
        router = router.merge(crate::link::routes(st));
        println!("IAM Link ativo neste endereço (token: iam link token)");
    }
    let listener = tokio::net::TcpListener::bind(addr).await?;
    let url = format!("http://{}", addr.replace("0.0.0.0", "127.0.0.1"));
    println!("IAM web em {url}  (Ctrl+C para sair)");
    if open {
        let _ = if cfg!(windows) {
            std::process::Command::new("cmd")
                .args(["/C", "start", "", &url])
                .spawn()
        } else {
            std::process::Command::new("xdg-open").arg(&url).spawn()
        };
    }
    axum::serve(listener, router).await?;
    Ok(())
}
