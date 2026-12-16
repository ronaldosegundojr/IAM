//! Runtime compartilhado (config, recursos, MCP, roteador) e persistência de sessões.

use crate::agent::Agent;
use crate::config::{iam_home, Config};
use crate::llm::Router;
use crate::mcp::McpManager;
use crate::resources::Resources;
use crate::tools::{Approver, ToolCtx};
use crate::types::{AgentEvent, Message};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::{mpsc, Mutex};

#[derive(Clone)]
pub struct Runtime {
    pub cfg: Arc<Config>,
    pub resources: Arc<Resources>,
    pub mcp: McpManager,
    pub router: Router,
    pub cwd: PathBuf,
}

impl Runtime {
    pub async fn init(cwd: &Path, with_mcp: bool) -> Result<Self> {
        let cfg = Config::load(cwd)?;
        let resources = Resources::load(&cfg, cwd);
        let mcp = if with_mcp {
            McpManager::start(&resources.mcp).await
        } else {
            McpManager::default()
        };
        let router = Router::from_config(&cfg);
        Ok(Self {
            cfg: Arc::new(cfg),
            resources: Arc::new(resources),
            mcp,
            router,
            cwd: cwd.to_path_buf(),
        })
    }

    pub fn agent(
        &self,
        events: mpsc::UnboundedSender<AgentEvent>,
        approver: Arc<dyn Approver>,
        model: &str,
        mode: &str,
    ) -> Agent {
        // pasta principal das conversas novas: a da configuração, se existir; senão onde o IAM foi aberto
        let main = self
            .cfg
            .workspace
            .default_dir
            .as_deref()
            .map(|d| PathBuf::from(crate::tools::shellexpand_home(d)))
            .filter(|p| p.is_dir())
            .unwrap_or_else(|| self.cwd.clone());
        let ctx = ToolCtx {
            cwd: main.clone(),
            cfg: self.cfg.clone(),
            resources: self.resources.clone(),
            mcp: self.mcp.clone(),
            router: self.router.clone(),
            events,
            approver,
            mode: Arc::new(Mutex::new(mode.to_string())),
            always: Default::default(),
            todos: Default::default(),
            browser: Default::default(),
            notebooks: Arc::new(std::sync::Mutex::new(
                std::env::var("IAM_NOTEBOOKS")
                    .map(|s| s.split(',').filter(|x| !x.is_empty()).map(String::from).collect())
                    .unwrap_or_default(),
            )),
            vision_off: Default::default(),
            model: model.to_string(),
            depth: 0,
            agent_name: "main".into(),
            folders: Arc::new(std::sync::Mutex::new(crate::tools::Folders { main, extra: vec![] })),
        };
        Agent::new(ctx, model.to_string())
    }
}

#[derive(Serialize, Deserialize)]
pub struct SavedSession {
    pub id: String,
    pub cwd: String,
    pub model: String,
    pub updated: String,
    pub title: String,
    pub messages: Vec<Message>,
}

pub fn sessions_dir() -> PathBuf {
    iam_home().join("sessions")
}

/// Título da conversa: preserva o que já existe (inclusive renomeado à mão) e, para
/// conversas novas ou cujo título era só um resumo de compactação/handoff, usa a
/// primeira pergunta de verdade do usuário.
pub(crate) fn next_title(messages: &[Message], prev: Option<&str>) -> String {
    // resumos da compactação (e o handoff de conversas antigas) não servem de título:
    // procura a primeira pergunta de verdade do usuário
    let is_summary = |t: &str| {
        let t = t.trim_start();
        t.starts_with("[Resumo") || t.starts_with("# Handoff") || t.contains("# Handoff — resumo")
    };
    let clean = |m: &Message| -> String {
        let t = m.text();
        // o título não deve mostrar os trechos de notebook juntados à pergunta
        let t = match t.find("</fontes_notebook>") {
            Some(i) => t[i + "</fontes_notebook>".len()..].trim_start(),
            None => t.trim_start_matches("[trechos do notebook usados nesta pergunta foram omitidos]").trim_start(),
        };
        t.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(80).collect()
    };
    let derived = messages
        .iter()
        .filter(|m| m.role == crate::types::Role::User)
        .find(|m| {
            let t = m.text();
            !is_summary(t) && !t.starts_with("<tool_result") && !t.trim().is_empty()
        })
        .map(clean)
        .unwrap_or_else(|| {
            // a compactação pode ter substituído a pergunta original pelo resumo:
            // usa o começo do resumo em vez de deixar a conversa sem título
            messages
                .iter()
                .find(|m| m.role == crate::types::Role::User)
                .map(|m| {
                    let t = m
                        .text()
                        .trim_start_matches("[Resumo automático do histórico (compactação)]")
                        .trim();
                    t.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(80).collect()
                })
                .unwrap_or_default()
        });
    match prev {
        Some(t) if !t.trim().is_empty() && !is_summary(t) => t.to_string(),
        Some(t) if derived.is_empty() => t.to_string(),
        _ => derived,
    }
}

pub fn save(id: &str, cwd: &Path, model: &str, messages: &[Message]) -> Result<()> {
    if messages.is_empty() {
        return Ok(());
    }
    std::fs::create_dir_all(sessions_dir())?;
    let path = sessions_dir().join(format!("{}.json", crate::mcp::sanitize(id)));
    let prev: Option<SavedSession> = std::fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok());
    let title = next_title(messages, prev.as_ref().map(|p| p.title.as_str()));
    let s = SavedSession {
        id: id.into(),
        cwd: cwd.display().to_string(),
        model: model.into(),
        updated: chrono::Local::now().to_rfc3339(),
        title,
        messages: messages.to_vec(),
    };
    std::fs::write(path, serde_json::to_string(&s)?)?;
    Ok(())
}

pub fn list() -> Vec<SavedSession> {
    let mut v: Vec<SavedSession> = std::fs::read_dir(sessions_dir())
        .map(|rd| {
            rd.flatten()
                .filter_map(|e| std::fs::read_to_string(e.path()).ok())
                .filter_map(|s| serde_json::from_str(&s).ok())
                .collect()
        })
        .unwrap_or_default();
    v.sort_by(|a, b| b.updated.cmp(&a.updated));
    v
}

/// Notebooks (RAG) anexados a uma conversa.
/// Pastas da conversa: [principal, extras...]
pub fn save_folders(id: &str, folders: &[String]) {
    let _ = std::fs::create_dir_all(sessions_dir());
    let p = sessions_dir().join(format!("{}.folders.json", crate::mcp::sanitize(id)));
    let _ = std::fs::write(p, serde_json::to_string(folders).unwrap_or_default());
}

pub fn load_folders(id: &str) -> Vec<String> {
    std::fs::read_to_string(sessions_dir().join(format!("{}.folders.json", crate::mcp::sanitize(id))))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save_notebooks(id: &str, ids: &[String]) {
    let _ = std::fs::create_dir_all(sessions_dir());
    let _ = std::fs::write(
        sessions_dir().join(format!("{}.notebooks.json", crate::mcp::sanitize(id))),
        serde_json::to_string(ids).unwrap_or_default(),
    );
}
pub fn load_notebooks(id: &str) -> Vec<String> {
    std::fs::read_to_string(sessions_dir().join(format!("{}.notebooks.json", crate::mcp::sanitize(id))))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn load(id: &str) -> Option<SavedSession> {
    std::fs::read_to_string(sessions_dir().join(format!("{}.json", crate::mcp::sanitize(id))))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
}
