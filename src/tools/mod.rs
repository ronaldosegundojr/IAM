//! Ferramentas do agente + sistema de permissões.

pub mod browser;
pub mod desktop;
pub mod notebook_tool;
pub mod folders;
pub mod fs;
pub mod github;
pub mod meta;
pub mod models_tool;
pub mod office;
pub mod shell;
pub mod sql;
pub mod vision;
pub mod web;

use crate::config::Config;
use crate::llm::Router;
use crate::mcp::McpManager;
use crate::resources::Resources;
use crate::types::{AgentEvent, ToolSpec};
use anyhow::Result;
use async_trait::async_trait;
use globset::Glob;
use serde_json::Value;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::{mpsc, Mutex};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Category {
    Read,
    Write,
    Exec,
    Net,
    Browser,
    Meta,
    Mcp,
}

pub use crate::permissions::Act;

#[derive(Debug, Clone, PartialEq)]
pub enum Approval {
    Once,
    Always,
    Deny,
    /// muda o modo da conversa (ex.: autonomo, yolo) e permite esta ação
    Mode(String),
    /// ninguém respondeu no tempo configurado
    Timeout,
}

/// Pedido de autorização com a classe da ação e quanto tempo esperar.
pub struct ApprovalReq {
    pub tool: String,
    pub detail: String,
    pub act: Act,
    pub outside: bool,
    pub scope: String,
    pub wait_s: u64,
}

/// Quem responde pedidos de permissão e perguntas (terminal ou UI web).
#[async_trait]
pub trait Approver: Send + Sync {
    async fn approve(&self, req: &ApprovalReq) -> Approval;
    async fn ask(&self, question: &str, options: &[String]) -> String;
}

/// Aprova tudo (modo yolo / execução sem interface).
pub struct AutoApprove;
#[async_trait]
impl Approver for AutoApprove {
    async fn approve(&self, _: &ApprovalReq) -> Approval {
        Approval::Once
    }
    async fn ask(&self, _: &str, options: &[String]) -> String {
        options
            .first()
            .cloned()
            .unwrap_or_else(|| "(sem usuário presente: siga com a opção mais razoável)".into())
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Todo {
    pub content: String,
    pub status: String,
}

#[derive(Clone)]
pub struct ToolCtx {
    pub cwd: PathBuf,
    pub cfg: Arc<Config>,
    pub resources: Arc<Resources>,
    pub mcp: McpManager,
    pub router: Router,
    pub events: mpsc::UnboundedSender<AgentEvent>,
    pub approver: Arc<dyn Approver>,
    pub mode: Arc<Mutex<String>>,
    pub always: Arc<Mutex<HashSet<String>>>,
    pub todos: Arc<Mutex<Vec<Todo>>>,
    pub browser: Arc<Mutex<Option<browser::Cdp>>>,
    /// notebooks (RAG) anexados à conversa
    pub notebooks: Arc<std::sync::Mutex<Vec<String>>>,
    /// visão desligada nesta conversa pelo botão do chat (o mmproj continua carregado)
    pub vision_off: Arc<std::sync::atomic::AtomicBool>,
    pub model: String,
    pub depth: usize,
    pub agent_name: String,
    /// pastas desta conversa: principal (vira a pasta de trabalho no próximo passo) e extras liberadas
    pub folders: Arc<std::sync::Mutex<Folders>>,
}

#[derive(Debug, Clone, Default)]
pub struct Folders {
    pub main: PathBuf,
    pub extra: Vec<PathBuf>,
}

impl ToolCtx {
    /// Pastas em que o agente pode trabalhar sem pedir "fora da pasta": a principal, as extras da
    /// conversa e as confiáveis da configuração.
    pub fn allowed_dirs(&self) -> Vec<PathBuf> {
        let mut v = vec![self.cwd.clone()];
        if let Ok(f) = self.folders.lock() {
            v.push(f.main.clone());
            v.extend(f.extra.iter().cloned());
        }
        v.extend(self.cfg.workspace.trusted_dirs.iter().map(|d| PathBuf::from(shellexpand_home(d))));
        v.retain(|p| !p.as_os_str().is_empty());
        v
    }

    pub fn is_allowed(&self, p: &Path) -> bool {
        self.allowed_dirs().iter().any(|d| crate::permissions::is_inside(d, p))
    }

    pub fn resolve(&self, p: &str) -> PathBuf {
        let p = shellexpand_home(p);
        let pb = PathBuf::from(&p);
        if pb.is_absolute() {
            pb
        } else {
            self.cwd.join(pb)
        }
    }
}

pub fn shellexpand_home(p: &str) -> String {
    if let Some(rest) = p.strip_prefix("~") {
        if let Some(h) = dirs::home_dir() {
            return format!("{}{}", h.display(), rest);
        }
    }
    p.to_string()
}

#[async_trait]
pub trait Tool: Send + Sync {
    fn spec(&self) -> ToolSpec;
    fn category(&self) -> Category;
    /// Texto usado no pedido de permissão e no casamento de padrões (ex.: o comando do bash, o caminho do arquivo).
    fn subject(&self, _args: &Value) -> String {
        String::new()
    }
    async fn run(&self, args: Value, ctx: &ToolCtx) -> Result<String>;
}

pub fn builtin_tools() -> Vec<Arc<dyn Tool>> {
    vec![
        Arc::new(fs::ReadFile),
        Arc::new(fs::WriteFile),
        Arc::new(fs::EditFile),
        Arc::new(fs::ListDir),
        Arc::new(fs::GlobTool),
        Arc::new(fs::Grep),
        Arc::new(fs::FindFiles),
        Arc::new(fs::MakeDir),
        Arc::new(shell::Bash),
        Arc::new(web::WebSearch),
        Arc::new(web::WebFetch),
        Arc::new(browser::Browser),
        Arc::new(desktop::Desktop),
        Arc::new(notebook_tool::NotebookSearch),
        Arc::new(notebook_tool::NotebookRead),
        Arc::new(notebook_tool::NotebookAdd),
        Arc::new(github::Github),
        Arc::new(vision::Vision),
        Arc::new(sql::Sql),
        Arc::new(crate::docs::CreateXlsx),
        Arc::new(crate::docs::CreatePdf),
        Arc::new(crate::docs::CreatePptx),
        Arc::new(crate::docs::CreateDocx),
        Arc::new(office::PreviewDocument),
        Arc::new(folders::FoldersTool),
        Arc::new(office::CheckEnvironment),
        Arc::new(office::InstallDependency),
        Arc::new(crate::diagram::CreateDiagram),
        Arc::new(models_tool::ModelsTool),
        Arc::new(meta::TodoWrite),
        Arc::new(meta::AskUser),
        Arc::new(meta::SkillTool),
        Arc::new(meta::TaskTool),
        Arc::new(meta::MemoryTool),
        Arc::new(meta::ChatSearch),
    ]
}

fn pattern_match(pat: &str, tool: &str, subject: &str) -> bool {
    let (ptool, psub) = pat.split_once(':').unwrap_or((pat, "*"));
    let tool_ok = Glob::new(ptool)
        .map(|g| g.compile_matcher().is_match(tool))
        .unwrap_or(ptool == tool);
    if !tool_ok {
        return false;
    }
    if psub == "*" {
        return true;
    }
    // prefixo com '*' no fim (comandos) ou glob (caminhos)
    if let Some(pre) = psub.strip_suffix('*') {
        if subject.starts_with(pre) {
            return true;
        }
    }
    Glob::new(psub)
        .map(|g| g.compile_matcher().is_match(subject))
        .unwrap_or(false)
}

fn tool_alias(name: &str) -> &str {
    match name {
        "write_file" | "edit_file" | "make_dir" => "write",
        "read_file" | "list_dir" | "glob" | "grep" | "find_files" => "read",
        n => n,
    }
}

pub enum Decision {
    Allow,
    Deny(String),
}

/// Classe de risco da chamada (decidida pelo IAM, não pelo modelo) e se toca arquivo fora da pasta de trabalho.
pub fn classify_call(ctx: &ToolCtx, tool: &dyn Tool, name: &str, args: &Value) -> (Act, bool) {
    use crate::permissions::{classify_command, classify_mcp, target_path};
    if name.starts_with("mcp__") {
        return (classify_mcp(name), false);
    }
    let sql_kind = || {
        let q = args.to_string().to_lowercase();
        if ["drop ", "delete ", "truncate "].iter().any(|w| q.contains(w)) {
            Act::Delete
        } else {
            Act::Edit
        }
    };
    let act = match name {
        "bash" => classify_command(&tool.subject(args)),
        "github" => if github::is_mutating(args) { Act::Send } else { Act::Read },
        "browser" => if browser::is_mutating(args) { Act::Send } else { Act::Read },
        "desktop" => if desktop::is_mutating(args) { Act::Send } else { Act::Read },
        "sql" => if sql::is_mutating(args) { sql_kind() } else { Act::Read },
        "models" => match args["action"].as_str().unwrap_or("") {
            "download" => Act::Download,
            "load" | "unload" => Act::Exec,
            _ => Act::Read,
        },
        "notebook_add" => Act::Edit,
        _ => match tool.category() {
            Category::Read if ctx.cfg.workspace.restrict => {
                // leitura restrita às pastas liberadas
                let outside = target_path(args)
                    .or_else(|| args.get("dir").and_then(|v| v.as_str()).map(String::from))
                    .map(|p| !ctx.is_allowed(&ctx.resolve(&p)))
                    .unwrap_or(false);
                return (Act::Read, outside);
            }
            Category::Read | Category::Net | Category::Meta => Act::Read,
            Category::Write => {
                let p = target_path(args).map(|p| ctx.resolve(&p));
                let outside = p.as_ref().map(|p| !ctx.is_allowed(p)).unwrap_or(false);
                let exists = p.as_ref().map(|p| p.exists()).unwrap_or(false);
                let act = if name == "edit_file" || exists { Act::Edit } else { Act::Create };
                return (act, outside);
            }
            Category::Exec => Act::Exec,
            Category::Browser | Category::Mcp => Act::Send,
        },
    };
    (act, false)
}

/// O que o modo da conversa faz com cada classe: "allow" | "ask" | "deny".
pub fn policy_for(cfg: &crate::config::Config, mode: &str, act: Act, outside: bool) -> String {
    let file_like = matches!(act, Act::Edit | Act::Create);
    let p: &str = match mode {
        "plan" => if act == Act::Read { "allow" } else { "deny" },
        "yolo" => if act == Act::System && cfg.permissions.yolo_asks_system { "ask" } else { "allow" },
        "autonomo" => {
            let base = cfg.permissions.autonomo.get(act);
            if outside && file_like {
                crate::permissions::stricter(base, &cfg.permissions.autonomo.outside)
            } else {
                base
            }
        }
        "auto-edit" => {
            if act == Act::Read || (file_like && !outside) { "allow" } else { "ask" }
        }
        _ => if act == Act::Read { "allow" } else { "ask" },
    };
    p.to_string()
}

/// Decide se a ferramenta pode rodar: regras deny/allow, modo de permissão e, se preciso, pergunta ao usuário.
pub async fn check_permission(
    ctx: &ToolCtx,
    tool: &dyn Tool,
    name: &str,
    args: &Value,
) -> Decision {
    let subject = tool.subject(args);
    let alias = tool_alias(name);
    for p in &ctx.cfg.permissions.deny {
        if pattern_match(p, name, &subject) || pattern_match(p, alias, &subject) {
            return Decision::Deny(format!("bloqueado pela regra de permissão '{p}'"));
        }
    }
    let mode = ctx.mode.lock().await.clone();
    let (act, outside) = classify_call(ctx, tool, name, args);
    let mut policy = policy_for(&ctx.cfg, &mode, act, outside);
    if act == Act::Read && outside && ctx.cfg.workspace.restrict && mode != "yolo" {
        policy = "ask".into();
    }
    if policy == "allow" {
        return Decision::Allow;
    }
    if policy == "deny" {
        return Decision::Deny(if mode == "plan" {
            "modo plano ativo: apenas leitura e pesquisa. Apresente o plano ao usuário.".into()
        } else {
            format!(
                "bloqueado pela política do modo {mode}: \"{}\" não é permitido. Siga sem esta ação ou peça ao usuário para mudar a política.",
                act.label()
            )
        });
    }
    // regras allow do usuário (em comandos encadeados, só valem se nada no encadeamento for mais arriscado que rodar um comando)
    let chained = name == "bash" && subject.contains([';', '|', '&', '\n']);
    if !(chained && act > Act::Exec) {
        for p in &ctx.cfg.permissions.allow {
            if pattern_match(p, name, &subject) || pattern_match(p, alias, &subject) {
                return Decision::Allow;
            }
        }
    }
    let scope = if name == "bash" {
        subject.split_whitespace().next().unwrap_or("").to_lowercase()
    } else if matches!(act, Act::Edit | Act::Create) {
        crate::permissions::target_path(args)
            .map(|p| ctx.resolve(&p).parent().map(|d| d.display().to_string()).unwrap_or_default())
            .unwrap_or_default()
    } else {
        String::new()
    };
    let key = format!("{name}:{}:{scope}", act.key());
    if ctx.always.lock().await.contains(&key) {
        return Decision::Allow;
    }
    let detail = if subject.is_empty() {
        crate::types::truncate(&args.to_string(), 600)
    } else {
        subject.clone()
    };
    // ferramentas em paralelo: um pedido de permissão por vez
    static ASK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _g = ASK.lock().await;
    if ctx.always.lock().await.contains(&key) {
        return Decision::Allow;
    }
    let wait = ctx.cfg.permissions.wait_s;
    let req = ApprovalReq {
        tool: name.to_string(),
        detail,
        act,
        outside,
        scope: scope.clone(),
        wait_s: wait,
    };
    match ctx.approver.approve(&req).await {
        Approval::Once => Decision::Allow,
        Approval::Always => {
            ctx.always.lock().await.insert(key);
            Decision::Allow
        }
        Approval::Mode(m) => {
            *ctx.mode.lock().await = m;
            Decision::Allow
        }
        Approval::Deny => Decision::Deny(
            "o usuário negou esta ação. Pergunte como prosseguir ou tente outra abordagem.".into(),
        ),
        Approval::Timeout => Decision::Deny(format!(
            "o usuário não respondeu em {} (provavelmente está ausente). NÃO faça esta ação agora: continue com tudo o que for possível sem ela e, no final, liste claramente o que ficou aguardando autorização.",
            if wait >= 60 { format!("{} min", wait / 60) } else { format!("{wait} s") }
        )),
    }
}

pub fn arg_str<'a>(a: &'a Value, k: &str) -> Result<&'a str> {
    a.get(k)
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("parâmetro obrigatório ausente: {k}"))
}

pub fn rel(base: &Path, p: &Path) -> String {
    p.strip_prefix(base).unwrap_or(p).display().to_string()
}
