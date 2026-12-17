//! Loop do agente: monta o prompt de sistema, chama o modelo, executa ferramentas e repete.

use crate::llm::{Delta, Endpoint};
use crate::resources::AgentDef;
use crate::tools::{builtin_tools, check_permission, Decision, Tool, ToolCtx};
use crate::types::{
    estimate_tokens, truncate, AgentEvent, FunctionCall, Message, Role, ToolCall, ToolSpec,
};
use anyhow::{bail, Result};
use serde_json::Value;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// Espera até alguém pedir para interromper (botão Parar / Ctrl+C).
/// Usado em `select!` junto com a chamada ao modelo e com as ferramentas, para parar na hora.
pub async fn wait_cancel(cancel: Arc<AtomicBool>) {
    loop {
        if cancel.load(Ordering::SeqCst) {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(120)).await;
    }
}

/// Assinatura (hash) de uma chamada de ferramenta junto com o resultado que ela devolveu.
/// Usada para detectar o modelo repetindo a mesma ação sem efeito (laço).
fn tool_fingerprint(name: &str, args: &str, out: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    name.hash(&mut h);
    args.hash(&mut h);
    out.hash(&mut h);
    h.finish()
}

/// Escolhe onde cortar o histórico para compactar sem quebrar a sequência de ferramentas:
/// mantém as últimas mensagens (o modelo continua de onde parou) e nunca começa o trecho
/// mantido por um resultado de ferramenta órfão nem termina o trecho resumido com uma
/// chamada de ferramenta sem a resposta.
pub(crate) fn compact_cut(messages: &[Message], keep_recent: usize) -> Option<usize> {
    let n = messages.len();
    if n < 4 {
        return None;
    }
    let keep = keep_recent.max(2).min(n - 1);
    let mut cut = n - keep;
    while cut > 1 {
        let m = &messages[cut];
        let orphan_user = m.role == Role::User && m.text().starts_with("<tool_result");
        let dangling_call = matches!(messages[cut - 1].tool_calls, Some(_));
        if matches!(m.role, Role::User | Role::Assistant) && !orphan_user && !dangling_call {
            return Some(cut);
        }
        cut -= 1;
    }
    None
}

/// Arquivo que o usuário pediu para gerar nesta tarefa (planilha, Word, apresentação).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Deliverable {
    pub(crate) tool: &'static str,
    label: &'static str,
    skill: &'static str,
}

/// Ferramentas de exploração que podem ser desativadas temporariamente quando o agente
/// entra em laço ou passa do limite de passos com um documento prometido ainda pendente.
pub(crate) const EXPLORATION_TOOLS: &[&str] = &[
    "bash", "read_file", "write_file", "edit_file", "list_dir", "make_dir", "glob", "grep",
    "find_files", "notebook_search", "notebook_read", "notebook_add", "web_search", "web_fetch",
    "browser", "desktop", "github", "sql", "models", "task", "vision", "install_dependency",
    "check_environment",
];
/// Depois deste número de passos com um documento pendente, o IAM encerra a exploração
/// e deixa disponíveis as ferramentas de entrega. Evita laços longos de "só explorar".
const DELIVERABLE_STEP_LIMIT: usize = 30;
/// Se nem com a exploração bloqueada o documento sair, desiste depois destas tentativas.
const DELIVERABLE_FORCE_TURNS: usize = 6;

const CREATE_WORDS: &[&str] = &[
    "criar", "crie", "cria", "gerar", "gere", "gera", "fazer", "faça", "faca",
    "monte", "montar", "produzir", "produza", "salvar", "salve", "converter", "converta",
    "atualizar", "atualize", "melhorar", "melhore", "refazer", "refaça", "refaca",
    "entregar", "entregue", "create", "generate", "make", "build", "produce", "save",
    "convert", "update", "improve", "redo", "crear", "genere", "generar", "hacer", "haga",
    "producir", "guardar", "convertir", "actualizar", "mejorar",
];

/// Palavras que indicam que o formato é o assunto da pergunta, não um arquivo a produzir.
const NOT_DELIVERABLE_WORDS: &[&str] = &[
    "resumo", "resumir", "resuma", "explicar", "explique", "análise", "analise",
    "analisar", "entender", "entenda", "ler", "leia", "read", "summary", "summarize",
    "explain", "analyze", "analysis",
];

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Detecta pedidos de geração de documentos (`.xlsx`, Word, apresentação) para garantir que
/// a tarefa termine com o arquivo gerado, e não só com exploração dos dados de entrada.
pub(crate) fn detect_deliverable(text: &str) -> Option<Deliverable> {
    let t = text.to_lowercase();
    let chars: Vec<char> = t.chars().collect();
    let formats: &[(&str, Deliverable)] = &[
        ("xlsx", Deliverable { tool: "create_xlsx", label: "uma planilha .xlsx", skill: "planilhas-design" }),
        ("excel", Deliverable { tool: "create_xlsx", label: "uma planilha .xlsx", skill: "planilhas-design" }),
        ("planilha", Deliverable { tool: "create_xlsx", label: "uma planilha .xlsx", skill: "planilhas-design" }),
        ("spreadsheet", Deliverable { tool: "create_xlsx", label: "uma planilha .xlsx", skill: "planilhas-design" }),
        ("docx", Deliverable { tool: "create_docx", label: "um documento Word .docx", skill: "documentos-word" }),
        ("word", Deliverable { tool: "create_docx", label: "um documento Word .docx", skill: "documentos-word" }),
        ("pptx", Deliverable { tool: "create_pptx", label: "uma apresentação .pptx", skill: "apresentacoes-design" }),
        ("powerpoint", Deliverable { tool: "create_pptx", label: "uma apresentação .pptx", skill: "apresentacoes-design" }),
        ("apresentação", Deliverable { tool: "create_pptx", label: "uma apresentação .pptx", skill: "apresentacoes-design" }),
        ("apresentacao", Deliverable { tool: "create_pptx", label: "uma apresentação .pptx", skill: "apresentacoes-design" }),
    ];
    for (kw, d) in formats {
        let k: Vec<char> = kw.chars().collect();
        if k.is_empty() || chars.len() < k.len() {
            continue;
        }
        for i in 0..=chars.len() - k.len() {
            if chars[i..i + k.len()] != k[..] {
                continue;
            }
            if i > 0 && is_word_char(chars[i - 1]) {
                continue;
            }
            if i + k.len() < chars.len() && is_word_char(chars[i + k.len()]) {
                continue;
            }
            let before: String = chars[i.saturating_sub(70)..i].iter().collect();
            let after_end = (i + k.len() + 45).min(chars.len());
            let after: String = chars[i + k.len()..after_end].iter().collect();
            let has_create = CREATE_WORDS.iter().any(|v| before.contains(v) || after.contains(v));
            let blocked = NOT_DELIVERABLE_WORDS
                .iter()
                .any(|v| before.contains(v) || after.contains(v));
            if has_create && !blocked {
                return Some(*d);
            }
        }
    }
    None
}

fn looks_like_continuation(text: &str) -> bool {
    let t = text.trim().to_lowercase();
    let cont = [
        "continue", "continua", "prossiga", "segue", "termine", "finalize", "entregue",
        "conclua", "pode", "faça", "faca", "faz", "vai", "go on", "siga", "ok",
    ];
    cont.iter().any(|k| t.contains(k)) || t.chars().count() < 24
}

pub struct Agent {
    pub ctx: ToolCtx,
    pub tools: Vec<Arc<dyn Tool>>,
    pub messages: Vec<Message>,
    pub model_spec: String,
    pub endpoint: Option<(Endpoint, String)>,
    pub cancel: Arc<AtomicBool>,
    pub include_mcp: bool,
    pub system_override: Option<String>,
    /// Pré-prompt escolhido nesta sessão (None = preset do modelo ou config.system_prompt)
    pub prompt: Option<String>,
    /// Formato de ferramentas decidido para o modelo atual ("native" | "xml"); None = ainda não decidido
    pub tool_fmt: Option<String>,
    /// Contexto real do modelo carregado no servidor (LM Studio/Ollama/llama-server), se menor que o configurado
    pub real_ctx: Option<usize>,
    /// janela com que já tentamos recarregar para crescer (evita recarregar em loop)
    grow_tried: Option<usize>,
    /// Ferramentas MCP deixadas de fora por falta de espaço no contexto (avisado uma vez)
    mcp_dropped_warned: bool,
    /// Ferramentas desativadas nesta execução por repetição/laço (limpas no início de cada run)
    pub blocked_tools: Vec<String>,
    /// Caracteres por token, calibrado com a contagem real devolvida pelo servidor a cada resposta
    pub chars_per_token: f64,
    pub last_real: Option<u64>,
}

/// Quanto do contexto está ocupado, em tokens (estimativa calibrada pelo servidor).
#[derive(Debug, Clone, serde::Serialize)]
pub struct ContextReport {
    pub window: usize,
    pub system: usize,
    pub tools: usize,
    pub history: usize,
    pub used: usize,
    /// espaço guardado para a resposta do modelo
    pub reserve: usize,
    pub free: usize,
    pub messages: usize,
    /// contagem real do último pedido (prompt + resposta), se o servidor informou
    pub last_real: Option<u64>,
}

fn msg_chars(m: &Message) -> usize {
    m.text().len()
        + m.tool_calls
            .as_ref()
            .map(|c| c.iter().map(|t| t.function.arguments.len() + 20).sum())
            .unwrap_or(0)
        + 8
}

fn is_tool_msg(m: &Message) -> bool {
    m.role == Role::Tool || (m.role == Role::User && m.text().starts_with("<tool_result"))
}

/// Mantém o começo e o fim de um texto longo, com um aviso no meio.
pub fn head_tail(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut h = (max * 7 / 10).min(s.len());
    while !s.is_char_boundary(h) {
        h -= 1;
    }
    let mut t = s.len() - (max * 3 / 10).min(s.len());
    while !s.is_char_boundary(t) {
        t += 1;
    }
    format!(
        "{}\n[… {} caracteres cortados pelo IAM para caber no contexto; peça um trecho específico se precisar …]\n{}",
        &s[..h],
        t - h,
        &s[t..]
    )
}

/// Nomes de ferramentas do Claude Code → nomes do IAM (para agentes no formato do Claude).
fn map_tool_name(n: &str) -> String {
    match n {
        "Read" => "read_file",
        "Write" => "write_file",
        "Edit" | "MultiEdit" => "edit_file",
        "Bash" | "PowerShell" => "bash",
        "Grep" => "grep",
        "Glob" => "glob",
        "LS" => "list_dir",
        "WebFetch" => "web_fetch",
        "WebSearch" => "web_search",
        "TodoWrite" => "todo_write",
        "Task" | "Agent" => "task",
        "Skill" => "skill",
        "AskUserQuestion" => "ask_user",
        other => other,
    }
    .to_string()
}

impl Agent {
    pub fn new(ctx: ToolCtx, model_spec: String) -> Self {
        Self {
            ctx,
            tools: builtin_tools(),
            messages: vec![],
            model_spec,
            endpoint: None,
            cancel: Arc::new(AtomicBool::new(false)),
            include_mcp: true,
            system_override: None,
            prompt: None,
            tool_fmt: None,
            real_ctx: None,
            grow_tried: None,
            mcp_dropped_warned: false,
            blocked_tools: vec![],
            chars_per_token: 3.3,
            last_real: None,
        }
    }

    pub fn model_id(&self) -> String {
        self.endpoint
            .as_ref()
            .map(|e| e.1.clone())
            .unwrap_or_else(|| self.model_spec.clone())
    }

    /// Nome do provider do modelo atual ("gguf", "lmstudio", "gauss8d"…).
    /// Usa o endpoint resolvido quando disponível e, se ainda não houver, o prefixo de `model_spec`.
    pub fn provider_name(&self) -> String {
        if let Some((e, _)) = &self.endpoint {
            return e.name.clone();
        }
        self.model_spec
            .split_once("::")
            .map(|(p, _)| p.to_string())
            .unwrap_or_default()
    }

    pub fn prompt_name(&self) -> String {
        self.prompt
            .clone()
            .or_else(|| self.ctx.cfg.preset_for(&self.model_id()).system_prompt)
            .unwrap_or_else(|| self.ctx.cfg.system_prompt.clone())
    }

    pub fn context_window(&self) -> usize {
        // limite do preset/config, sem passar do máximo do modelo quando conhecido
        let c = self
            .ctx
            .cfg
            .context_for(&self.model_id(), &self.provider_name());
        match self.real_ctx {
            Some(r) if r >= 512 && r < c => r,
            _ => c,
        }
    }

    fn tok(&self, chars: usize) -> usize {
        (chars as f64 / self.chars_per_token.max(1.0)).ceil() as usize
    }

    /// Espaço reservado para a resposta: max_tokens do preset (padrão 8192), no máximo 1/4 da janela.
    pub fn reply_reserve(&self) -> usize {
        let win = self.context_window();
        let mt = self
            .ctx
            .cfg
            .preset_for(&self.model_id())
            .max_tokens
            .unwrap_or(8192) as usize;
        mt.min(win / 4).max(256)
    }

    /// Ocupação atual do contexto: instruções, ferramentas e histórico.
    pub fn context_report(&self) -> ContextReport {
        let window = self.context_window();
        let system = self.tok(self.system_prompt().len());
        let tools = if self.tool_format() == "xml" {
            0
        } else {
            self.tok(
                self.tool_specs()
                    .iter()
                    .map(|t| t.name.len() + t.description.len() + t.parameters.to_string().len() + 40)
                    .sum(),
            )
        };
        let history = self.tok(self.messages.iter().map(msg_chars).sum());
        let used = system + tools + history;
        let reserve = self.reply_reserve();
        ContextReport {
            window,
            system,
            tools,
            history,
            used,
            reserve,
            free: window.saturating_sub(used),
            messages: self.messages.len(),
            last_real: self.last_real,
        }
    }

    /// Corta a saída de uma ferramenta para caber no espaço que sobra (dividido entre as chamadas restantes).
    fn fit_tool_output(&self, out: String, calls_left: usize) -> String {
        let r = self.context_report();
        let free = r.window.saturating_sub(r.used + r.reserve);
        let cap_tokens = (free / calls_left.max(1)).min(r.window / 5).max(300);
        let cap = (cap_tokens as f64 * self.chars_per_token) as usize;
        head_tail(&out, cap)
    }

    /// Garante que o próximo pedido cabe na janela: compacta, encurta saídas de ferramentas
    /// e, se nada adiantar, para com uma mensagem clara (em vez do erro 400 do servidor).
    async fn ensure_fits(&mut self) -> Result<()> {
        let win = self.context_window();
        let reserve = self.reply_reserve();
        if self.context_report().used + reserve <= win {
            return Ok(());
        }
        // GGUF carregado com janela menor que a configurada: recarrega com a janela do preset
        // (o llama-server não muda o contexto sem recarregar; o --fit reduz se não couber)
        let conf = self
            .ctx
            .cfg
            .context_for(&self.model_id(), &self.provider_name());
        let is_gguf = self.endpoint.as_ref().map(|e| e.0.name == "gguf").unwrap_or(false);
        if is_gguf && self.ctx.depth == 0 && win < conf && self.grow_tried != Some(win) {
            self.grow_tried = Some(win);
            let id = self.model_id();
            let _ = self.ctx.events.send(AgentEvent::Info {
                message: format!(
                    "a conversa precisa de ~{} tokens e o modelo está carregado com {win}: recarregando com até {conf} tokens (o prompt será lido de novo)",
                    self.context_report().used + reserve
                ),
            });
            let _ = crate::modelctl::unload(&self.ctx.cfg, &id).await;
            self.endpoint = None;
            self.real_ctx = None;
            self.tool_fmt = None;
            self.ensure_endpoint().await?;
            let novo = self.context_window();
            if novo > win {
                let _ = self.ctx.events.send(AgentEvent::Info {
                    message: format!("contexto aumentado de {win} para {novo} tokens"),
                });
                if self.context_report().used + reserve <= novo {
                    return Ok(());
                }
            } else {
                let _ = self.ctx.events.send(AgentEvent::Info {
                    message: format!("não coube mais contexto na memória (continua em {novo}); compactando a conversa"),
                });
            }
            return Box::pin(self.ensure_fits()).await;
        }
        let cancel_c = self.cancel.clone();
        let compacted = {
            let fut = self.compact(true);
            tokio::select! {
                r = fut => r.unwrap_or(false),
                _ = wait_cancel(cancel_c) => bail!("interrompido"),
            }
        };
        if compacted && self.context_report().used + reserve <= win {
            return Ok(());
        }
        for limit in [8000usize, 3000, 1200, 400] {
            let mut changed = false;
            for m in self.messages.iter_mut() {
                if is_tool_msg(m) && m.text().len() > limit {
                    m.content = Some(head_tail(m.text(), limit));
                    changed = true;
                }
            }
            if changed && self.context_report().used + reserve <= win {
                let _ = self.ctx.events.send(AgentEvent::Info {
                    message: "saídas de ferramentas encurtadas para caber no contexto".into(),
                });
                return Ok(());
            }
        }
        let r = self.context_report();
        if r.used + 512 <= win {
            let _ = self.ctx.events.send(AgentEvent::Info {
                message: format!(
                    "pouco espaço para a resposta: {} de {} tokens livres. Use /clear para limpar ou /context <tamanho> para aumentar.",
                    r.free, win
                ),
            });
            return Ok(());
        }
        bail!(
            "a conversa ocupa ~{} tokens e a janela é de {} (instruções {}, ferramentas {}, histórico {}). \
             Use /clear para limpar o contexto, /compact para resumir ou /context <tamanho> para aumentar a janela.",
            r.used, win, r.system, r.tools, r.history
        )
    }

    /// Define o tamanho do contexto do modelo atual (grava no preset dele) e descarrega o modelo
    /// para que o próximo pedido o carregue com a nova janela.
    pub async fn set_context(&mut self, n: usize) -> Result<String> {
        if n < 1024 {
            bail!("contexto mínimo: 1024 tokens");
        }
        let id = self.model_id();
        if id.is_empty() {
            bail!("nenhum modelo selecionado");
        }
        let mut disk = crate::config::Config::load_global()?;
        disk.update_preset_for(&id, |p| p.context_length = Some(n));
        disk.save()?;
        let mut cfg = (*self.ctx.cfg).clone();
        cfg.update_preset_for(&id, |p| p.context_length = Some(n));
        self.ctx.cfg = std::sync::Arc::new(cfg);
        let mut note = String::new();
        if let Some((ep, m)) = &self.endpoint {
            let spec = if ep.name == "gguf" {
                m.clone()
            } else {
                format!("{}::{m}", ep.name)
            };
            if crate::modelctl::unload(&self.ctx.cfg, &spec).await.is_ok() {
                note = " O modelo foi descarregado e será carregado de novo com a nova janela no próximo pedido.".into();
            }
        }
        let spec = self.model_spec.clone();
        self.set_model(&spec);
        Ok(format!("contexto de {id} definido para {n} tokens.{note}"))
    }

    /// Ferramentas que podem rodar em paralelo: só leem/pesquisam, ou são subagentes (que pedem
    /// permissão um de cada vez para o que alteram).
    fn parallel_safe(&self, name: &str) -> bool {
        if name == "task" {
            return true;
        }
        if name.starts_with("mcp__") {
            return false;
        }
        self.tools
            .iter()
            .find(|t| t.spec().name == name)
            .map(|t| {
                matches!(
                    t.category(),
                    crate::tools::Category::Read | crate::tools::Category::Net
                ) && name != "vision"
            })
            .unwrap_or(false)
    }

    /// Tokens aproximados de uma lista de ferramentas.
    fn specs_tokens(v: &[ToolSpec]) -> usize {
        v.iter()
            .map(|t| (t.name.len() + t.description.len() + t.parameters.to_string().len()) / 4 + 10)
            .sum()
    }

    pub fn restrict_tools(&mut self, allowed: &[String]) {
        let names: Vec<String> = allowed.iter().map(|n| map_tool_name(n)).collect();
        self.tools.retain(|t| names.contains(&t.spec().name));
        self.include_mcp = names.iter().any(|n| n.starts_with("mcp__"));
    }

    /// "core" (contexto pequeno: ferramentas essenciais, descrições curtas) ou "full".
    pub fn tool_profile(&self) -> String {
        let p = self
            .ctx
            .cfg
            .preset_for(&self.model_id())
            .tool_profile
            .unwrap_or_else(|| self.ctx.cfg.tool_profile.clone());
        // O Qwen4 base via invram-run costuma planejar em vez de chamar ferramentas
        // quando recebe o conjunto completo (~33 schemas). O perfil core (com as
        // ferramentas de planilha) é o padrão confiável para o Gauss8D.
        if p == "auto" && self.provider_name() == "gauss8d" {
            return "core".into();
        }
        match p.as_str() {
            "core" | "full" => p,
            _ => {
                if self.context_window() < 16384 {
                    "core".into()
                } else {
                    "full".into()
                }
            }
        }
    }

    pub fn tool_specs(&self) -> Vec<ToolSpec> {
        let mut v: Vec<ToolSpec> = self.tools.iter().map(|t| t.spec()).collect();
        if !self.blocked_tools.is_empty() {
            v.retain(|s| !self.blocked_tools.iter().any(|b| b == &s.name));
        }
        if !self.ctx.cfg.roles.vision_enabled || self.ctx.vision_off.load(Ordering::Relaxed) {
            v.retain(|s| s.name != "vision");
        }
        if self.ctx.notebooks.lock().unwrap().is_empty() {
            v.retain(|s| s.name != "notebook_search" && s.name != "notebook_read");
        }
        if self.ctx.depth >= 2 {
            v.retain(|s| s.name != "task");
        }
        let core = self.tool_profile() == "core";
        if core {
            const CORE: &[&str] = &[
                "read_file",
                "write_file",
                "edit_file",
                "list_dir",
                "make_dir",
                "glob",
                "grep",
                "bash",
                "web_search",
                "web_fetch",
                "skill",
                "ask_user",
                "todo_write",
                "folders",
                "memory",
                "chat_search",
                "create_xlsx",
                "preview_document",
            ];
            v.retain(|s| CORE.contains(&s.name.as_str()));
            for s in v.iter_mut() {
                // só a primeira frase da descrição
                let d = s
                    .description
                    .split(". ")
                    .next()
                    .unwrap_or(&s.description)
                    .to_string();
                s.description = truncate(&d, 160);
            }
        }
        if self.include_mcp && !core {
            // MCPs entram só até ~25% da janela (somando as ferramentas internas); o resto fica de fora
            let budget = self.context_window() / 4;
            let mut used = Self::specs_tokens(&v);
            for sp in self.ctx.mcp.specs() {
                let t = Self::specs_tokens(std::slice::from_ref(&sp));
                if used + t > budget {
                    continue;
                }
                used += t;
                v.push(sp);
            }
        }
        v
    }

    /// Quantas ferramentas MCP ficaram de fora por falta de espaço.
    fn mcp_dropped(&self) -> usize {
        if !self.include_mcp || self.tool_profile() == "core" {
            return 0;
        }
        let total = self.ctx.mcp.specs().len();
        let inc = self.tool_specs().iter().filter(|s| s.name.starts_with("mcp__")).count();
        total.saturating_sub(inc)
    }

    /// Encurta saídas de ferramentas antigas (fora das últimas trocas) para não lotar o contexto.
    /// RAG: junta à pergunta os trechos mais relevantes dos notebooks anexados, dentro do espaço livre.
    async fn attach_notebook_context(&self, input: String) -> String {
        if self.ctx.depth > 0 {
            return input;
        }
        let ids = self.ctx.notebooks.lock().unwrap().clone();
        if ids.is_empty() {
            return input;
        }
        let r = self.context_report();
        let free = r.window.saturating_sub(r.used + r.reserve + self.tok(input.len()));
        let budget = (free * 2 / 5).min(self.ctx.cfg.notebook_tokens.max(500));
        let _ = self.ctx.events.send(AgentEvent::Info {
            message: "buscando nas fontes do notebook…".into(),
        });
        match crate::notebook::context_block(
            &self.ctx.cfg,
            Some(&self.ctx.router),
            &ids,
            &input,
            budget,
            self.chars_per_token,
        )
        .await
        {
            Some(block) => format!("{block}{input}"),
            None => input,
        }
    }

    fn prune_old_tool_results(&mut self) {
        let last_user = self.messages.iter().rposition(|m| m.role == Role::User);
        for (idx, m) in self.messages.iter_mut().enumerate() {
            if Some(idx) != last_user && m.role == Role::User {
                if let Some(s) = crate::notebook::strip_block(m.text()) {
                    m.content = Some(s);
                }
            }
        }
        let n = self.messages.len();
        let keep_from = self
            .messages
            .iter()
            .rposition(|m| m.role == Role::User && !m.text().starts_with("<tool_result"))
            .unwrap_or(n);
        for m in self.messages[..keep_from].iter_mut() {
            let is_tool = m.role == Role::Tool
                || (m.role == Role::User && m.text().starts_with("<tool_result"));
            if is_tool && m.text().len() > 800 {
                let short = format!(
                    "{}
[... saida antiga encurtada automaticamente para economizar contexto; repita a acao se precisar]",
                    truncate(m.text(), 500)
                );
                m.content = Some(short);
            } else if !is_tool && m.text().len() > 4000 {
                m.content = Some(format!("{}
[... trecho antigo encurtado automaticamente]", truncate(m.text(), 3000)));
            }
        }
    }
    pub fn system_prompt(&self) -> String {
        let c = &self.ctx;
        let r = &c.resources;
        let os = if cfg!(windows) {
            "Windows (terminal: PowerShell)"
        } else {
            "Linux (terminal: bash)"
        };
        let mut s = String::new();
        match &self.system_override {
            Some(o) => s.push_str(o),
            None => s.push_str(&crate::prompts::resolve(&self.ctx.cwd, &self.prompt_name())),
        }
        let lang = &c.cfg.language;
        if lang != "auto" && !lang.is_empty() {
            s.push_str(&format!(
                "\nResponda sempre no idioma {lang}, a menos que o usuário peça outro.\n"
            ));
        }
        if !c.cfg.extra_instructions.trim().is_empty() {
            s.push_str(&format!(
                "\n# Instruções adicionais\n{}\n",
                c.cfg.extra_instructions
            ));
        }
        s.push_str(&format!(
            "\n# Ambiente\n- Sistema: {os} · {}\n- Diretório de trabalho: {}\n- Data: {}\n- Modelo: {}\n",
            os_desc(),
            c.cwd.display(),
            // só a data: com hora e minuto o começo do prompt mudava a cada minuto e o
            // llama-server perdia o cache (reprocessava a conversa inteira a cada passo)
            chrono::Local::now().format("%Y-%m-%d"),
            self.endpoint.as_ref().map(|e| format!("{} via {}", e.1, e.0.name)).unwrap_or_default()
        ));
        {
            let f = c.folders.lock().map(|f| f.clone()).unwrap_or_default();
            let extra: Vec<String> = f.extra.iter().map(|p| p.display().to_string()).collect();
            let trusted = &c.cfg.workspace.trusted_dirs;
            if !extra.is_empty() {
                s.push_str(&format!("- Outras pastas liberadas nesta conversa: {}\n", extra.join(" · ")));
            }
            if !trusted.is_empty() {
                s.push_str(&format!("- Pastas confiáveis: {}\n", trusted.join(" · ")));
            }
            s.push_str("- Se o usuário citar outra pasta ou projeto para trabalhar, peça acesso com a ferramenta folders (action=add; main=true se for o projeto principal) antes de mexer nela.\n");
        }
        if c.depth > 0 {
            s.push_str(&format!("- Você é o subagente '{}'. Termine com um relatório final completo; ele é tudo que o agente principal verá.\n", c.agent_name));
        }
        let names: Vec<String> = self.tool_specs().iter().map(|t| t.name.clone()).collect();
        // documentos de escritório: processo completo (planejar → gerar → revisar → entregar)
        let office: Vec<&str> = ["create_xlsx", "create_pptx", "create_docx", "create_pdf", "create_diagram"]
            .into_iter()
            .filter(|n| names.iter().any(|x| x == n))
            .collect();
        if !office.is_empty() {
            s.push_str(&format!(
                "- Documentos (apresentação, Word, planilha, PDF, diagrama): use {} — nunca escreva scripts (python-pptx, openpyxl, matplotlib) para isso. \
                 Processo: 1) carregue a skill do formato (apresentacoes-design, documentos-word, planilhas-design) e planeje o roteiro: público, mensagem principal, uma ideia por slide/seção, títulos que dizem a conclusão; \
                 2) calcule e confira os números antes; 3) gere; 4) leia os AVISOS DE LAYOUT e corrija; 5) rode preview_document e corrija o que a revisão visual apontar (até 2 rodadas); \
                 6) entregue dizendo onde salvou e o que tem.\n",
                office.join(", ")
            ));
        }
        if names.iter().any(|x| x == "install_dependency") {
            s.push_str("- Faltou programa ou biblioteca (LibreOffice, python-pptx, Tesseract…): chame install_dependency, que pergunta ao usuário e usa o comando certo para o sistema dele. Nunca instale escondido com pip/winget/apt.\n");
        }
        if names.iter().any(|n| n == "memory") {
            let mem = crate::memory::for_prompt(&c.cwd);
            if !mem.trim().is_empty() {
                s.push_str("\n# Memória persistente (entre conversas)\n");
                s.push_str(&mem);
                s.push_str("\nUse a ferramenta memory para acrescentar/corrigir fatos duráveis quando o usuário pedir para lembrar ou revelar preferências estáveis; não guarde segredos, senhas nem dados temporários.\n");
            } else {
                s.push_str("\n# Memória persistente\nUse a ferramenta memory (action=add) para guardar preferências ou fatos duráveis quando o usuário pedir para lembrar; não guarde segredos. O que for salvo aparece automaticamente neste prompt nas próximas conversas.\n");
            }
        }
        if names.iter().any(|n| n == "chat_search") {
            s.push_str("- Conversas anteriores: quando o usuário pedir para lembrar/retomar algo de outro chat, use chat_search com palavras-chave (ele devolve trechos e o id da conversa).\n");
        }
        let nbs = self.ctx.notebooks.lock().unwrap().clone();
        if !nbs.is_empty() {
            s.push_str("\n# Notebooks anexados (fontes do usuário)\n");
            s.push_str("Responda com base nestas fontes sempre que a pergunta for sobre elas, citando [n] dos trechos. \
                A cada pergunta chegam trechos relevantes em <fontes_notebook>; para mais, use notebook_search e notebook_read. \
                Não invente o que não está nas fontes.\n");
            s.push_str(&crate::notebook::overview(&nbs));
        }
        if names.iter().any(|n| n == "skill") && !r.skills.is_empty() {
            let core = self.tool_profile() == "core";
            let (limit, desc) = if core { (25, 0) } else { (60, 140) };
            s.push_str("\n# Skills disponíveis (chame a ferramenta skill com o nome)\n");
            if core {
                let names: Vec<&str> = r
                    .skills
                    .iter()
                    .take(limit)
                    .map(|k| k.name.as_str())
                    .collect();
                s.push_str(&names.join(", "));
                s.push('\n');
            } else {
                for sk in r.skills.iter().take(limit) {
                    let d = sk.description.split(". ").next().unwrap_or(&sk.description);
                    s.push_str(&format!(
                        "- {}: {}\n",
                        sk.name,
                        truncate(d, desc).replace('\n', " ")
                    ));
                }
            }
            if r.skills.len() > limit {
                s.push_str(&format!(
                    "(+{} skills; chame skill com um trecho do nome para buscar)\n",
                    r.skills.len() - limit
                ));
            }
        }
        if names.iter().any(|n| n == "task") && self.tool_profile() == "full" {
            s.push_str("\n# Subagentes disponíveis (ferramenta task)\n- general: agente de uso geral com todas as ferramentas\n");
            for a in &r.agents {
                s.push_str(&format!(
                    "- {}: {}\n",
                    a.name,
                    truncate(&a.description, 300)
                ));
            }
        }
        for cl in c.mcp.clients.iter() {
            if let Some(i) = &cl.instructions {
                s.push_str(&format!(
                    "\n# Instruções do servidor MCP {}\n{}\n",
                    cl.name,
                    truncate(i, 2000)
                ));
            }
        }
        if c.depth == 0 {
            for (p, m) in &r.memory {
                s.push_str(&format!(
                    "\n# Instruções de {}\n{}\n",
                    p.display(),
                    truncate(m, 12000)
                ));
            }
        }
        if self.tool_format() == "xml" {
            s.push_str("\n# Como usar ferramentas\nVocê executa ações chamando ferramentas. Para chamar, responda com uma linha exatamente neste formato (JSON válido, aspas duplas):\n<tool_call>{\"name\": \"NOME\", \"arguments\": {...}}</tool_call>\n\nExemplo — pedido \"crie oi.txt com olá\":\n<tool_call>{\"name\": \"write_file\", \"arguments\": {\"path\": \"oi.txt\", \"content\": \"olá\"}}</tool_call>\n\nRegras: não explique a ferramenta nem mostre comandos ao usuário; chame-a. O resultado chega em <tool_result>. Quando terminar, responda normalmente sem <tool_call>.\n\n## Ferramentas disponíveis\n");
            for t in self.tool_specs() {
                // assinatura compacta: nome(param: tipo, param?: tipo)
                let props = t.parameters["properties"]
                    .as_object()
                    .cloned()
                    .unwrap_or_default();
                let req: Vec<String> = t.parameters["required"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|x| x.as_str().map(String::from))
                            .collect()
                    })
                    .unwrap_or_default();
                let sig: Vec<String> = props
                    .iter()
                    .map(|(k, v)| {
                        format!(
                            "{k}{}: {}",
                            if req.contains(k) { "" } else { "?" },
                            v["type"].as_str().unwrap_or("any")
                        )
                    })
                    .collect();
                let desc = t.description.split(". ").next().unwrap_or(&t.description);
                s.push_str(&format!(
                    "- {}({}): {}\n",
                    t.name,
                    sig.join(", "),
                    truncate(desc, 200).replace('\n', " ")
                ));
            }
        }
        s
    }

    async fn ensure_endpoint(&mut self) -> Result<()> {
        if self.endpoint.is_none() {
            // modelo salvo na conversa/navegador que foi apagado do disco: usa o carregado (ou o automático)
            if self.model_spec.starts_with("gguf:") {
                if let Err(e) = crate::gguf::find(&self.ctx.cfg, &self.model_spec) {
                    if e.to_string().contains("nenhum GGUF corresponde") {
                        let live = crate::gguf::live_states().await;
                        let new = live.first().map(|s| s.model_id.clone()).unwrap_or_default();
                        let _ = self.ctx.events.send(AgentEvent::Info {
                            message: format!(
                                "{} não existe mais no disco; usando {}",
                                self.model_spec,
                                if new.is_empty() { "o modelo automático".to_string() } else { new.clone() }
                            ),
                        });
                        self.model_spec = new;
                    }
                }
            }
            if self.ctx.depth == 0
                && (self.model_spec.starts_with("gguf:") || self.model_spec.ends_with(".gguf"))
            {
                let _ = self.ctx.events.send(AgentEvent::Info {
                    message: format!(
                        "carregando {} (pode levar alguns minutos na primeira vez)…",
                        self.model_spec
                    ),
                });
            }
            let e = if self.model_spec.starts_with("gguf:") || self.model_spec.ends_with(".gguf") {
                let ev = self.ctx.events.clone();
                let label = self.model_spec.clone();
                let cb: crate::gguf::ProgressFn = std::sync::Arc::new(move |pct, phase| {
                    let _ = ev.send(AgentEvent::Progress {
                        label: label.clone(),
                        pct,
                        phase,
                    });
                });
                let (url, id) = self
                    .ctx
                    .router
                    .gguf
                    .ensure_with(&self.ctx.cfg, &self.model_spec, Some(cb))
                    .await?;
                (
                    crate::llm::Endpoint {
                        name: "gguf".into(),
                        base_url: url,
                        api_key: None,
                        kind: "openai".into(),
                        device: None,
                    },
                    id,
                )
            } else {
                self.ctx.router.resolve(&self.model_spec).await?
            };
            if self.ctx.depth == 0 {
                let _ = self.ctx.events.send(AgentEvent::Info {
                    message: format!("modelo: {} ({})", e.1, e.0.name),
                });
            }
            // subagentes herdam o modelo já resolvido
            self.ctx.model = if e.0.name == "gguf" {
                e.1.clone()
            } else {
                format!("{}::{}", e.0.name, e.1)
            };
            // Contexto real do modelo carregado (LM Studio/Ollama/llama-server) ou informado
            // pelo /health do invram-run (Gauss8D).
            {
                let ls = crate::modelctl::ps(&self.ctx.cfg).await;
                let id = e.1.trim_start_matches("gguf:").to_lowercase();
                self.real_ctx = ls
                    .iter()
                    .find(|l| {
                        let m = l.model.trim_start_matches("gguf:").to_lowercase();
                        m == id || m.ends_with(&id) || id.ends_with(&m)
                    })
                    .and_then(|l| l.context)
                    .map(|c| c as usize);
                let mut runner_short = false;
                if e.0.name == "gauss8d" {
                    if let Ok(h) = e.0.health().await {
                        if let Some(ms) = h["max_seq_len"].as_u64() {
                            self.real_ctx = Some(ms as usize);
                            runner_short = (ms as usize) < self.ctx.cfg.context_for(&e.1, &e.0.name);
                        }
                    }
                }
                if let Some(r) = self.real_ctx {
                    let c = self.ctx.cfg.context_for(&e.1, &e.0.name);
                    if r < c && self.ctx.depth == 0 {
                        let message = if runner_short {
                            format!(
                                "o invram-run está com max_seq_len={r}, menor que os {c} tokens configurados para o Gauss8D. \
                                 Inicie-o com --max-seq-len {c} ou ajuste a janela em Ajustes › Gauss8D; por enquanto o IAM usa {r}."
                            )
                        } else {
                            format!(
                                "o modelo foi carregado com contexto de {r} tokens (menor que os {c} configurados). \
                                 Para mais espaço, descarregue e carregue de novo com um contexto maior."
                            )
                        };
                        let _ = self.ctx.events.send(AgentEvent::Info {
                            message,
                        });
                    }
                }
            }
            self.endpoint = Some(e);
            if self.ctx.depth == 0 && !self.mcp_dropped_warned {
                let d = self.mcp_dropped();
                if d > 0 {
                    self.mcp_dropped_warned = true;
                    let _ = self.ctx.events.send(AgentEvent::Info {
                        message: format!("{d} ferramentas MCP ficaram de fora por não caberem no contexto. Desative conectores que não usa em Conectores, ou aumente o contexto."),
                    });
                }
            }
        }
        Ok(())
    }

    /// Se a mensagem cita imagens e há um modelo de visão diferente do principal, descreve-as antes
    /// e passa o texto para o modelo principal.
    async fn attach_image_descriptions(&self, input: &str) -> String {
        let cfg = &self.ctx.cfg;
        if self.ctx.depth > 0 || self.ctx.vision_off.load(Ordering::Relaxed) {
            return input.to_string();
        }
        let main = self
            .endpoint
            .as_ref()
            .map(|e| e.1.clone())
            .unwrap_or_default();
        let own = cfg.preset_for(&main).vision == Some(true);
        // sem modelo de visão definido e sem visão própria ligada: o agente usa a ferramenta se precisar
        let vis = match cfg.vision_model_for(&main) {
            Some(v) if cfg.roles.vision.is_some() || own => v,
            _ => return input.to_string(),
        };
        if !cfg.roles.auto_describe_images {
            return input.to_string();
        }
        let re = regex::Regex::new(
            r#"(?i)(?:"([^"]+\.(?:png|jpe?g|webp|gif|bmp))"|(\S+\.(?:png|jpe?g|webp|gif|bmp)))"#,
        )
        .unwrap();
        let mut paths = vec![];
        for c in re.captures_iter(input) {
            let p = c.get(1).or(c.get(2)).unwrap().as_str().to_string();
            let full = self.ctx.resolve(&p);
            if (full.exists() || p.starts_with("http")) && !paths.contains(&p) {
                paths.push(p);
            }
        }
        if paths.is_empty() {
            return input.to_string();
        }
        let _ = self.ctx.events.send(AgentEvent::Info {
            message: format!(
                "analisando {} imagem(ns) com o modelo de visão {vis}",
                paths.len()
            ),
        });
        let mut extra = String::new();
        for p in &paths {
            match crate::tools::vision::describe(&self.ctx, std::slice::from_ref(p), "").await {
                Ok((d, by)) => {
                    extra.push_str(&format!("\n\n[Imagem {p} — descrita por {by}]\n{d}"))
                }
                Err(e) => {
                    extra.push_str(&format!("\n\n[Imagem {p}: falha na análise de visão: {e}]"))
                }
            }
        }
        format!("{input}{extra}\n\n(Você não vê as imagens diretamente; use as descrições acima. Para perguntas específicas sobre elas, chame a ferramenta vision.)")
    }

    /// Decide o formato de ferramentas: "xml" se configurado ou se o chat template do GGUF não aceita ferramentas.
    pub fn tool_format(&self) -> String {
        if let Some(f) = &self.tool_fmt {
            return f.clone();
        }
        let f = self.ctx.cfg.tool_format_for(&self.model_id());
        match f.as_str() {
            "xml" => "xml".into(),
            "native-force" => "native".into(),
            _ => {
                let id = self.model_id();
                let is_gguf = id.starts_with("gguf:")
                    || self
                        .endpoint
                        .as_ref()
                        .map(|e| e.0.name == "gguf")
                        .unwrap_or(false);
                if is_gguf {
                    if let Ok(m) = crate::gguf::find(&self.ctx.cfg, &id) {
                        if !m.meta.template_supports_tools {
                            return "xml".into();
                        }
                    }
                }
                "native".into()
            }
        }
    }

    pub fn set_model(&mut self, spec: &str) {
        self.model_spec = spec.to_string();
        self.tool_fmt = None;
        self.endpoint = None;
        self.real_ctx = None;
    }

    pub fn reset(&mut self) {
        self.messages.clear();
        self.blocked_tools.clear();
    }

    /// Resume as mensagens antigas quando o contexto passa de ~60% da janela (ou se forçado).
    pub async fn compact(&mut self, force: bool) -> Result<bool> {
        // percentual configurável (padrão 70%): abaixo disso a compactação era disparada
        // vezes demais em modelos locais com contexto de 32k e muitas ferramentas
        let ratio = self.ctx.cfg.compact_at.clamp(0.3, 0.9);
        let limit = (self.context_window() as f64 * ratio as f64) as usize;
        if !force && self.context_report().used < limit {
            return Ok(false);
        }
        // guarda ~20% mais recentes (mínimo 6 mensagens) e resume o resto; o corte antigo
        // (sempre antes da última mensagem do usuário) re-resumia o mesmo prefixo a cada turno
        // em laços de ferramentas — uma chamada extra ao modelo por turno e cache do prompt perdido
        let keep = (self.messages.len() / 5).max(6);
        let Some(cut) = compact_cut(&self.messages, keep) else {
            return Ok(false);
        };
        let old: String = self.messages[..cut]
            .iter()
            .map(|m| {
                let calls = m
                    .tool_calls
                    .as_ref()
                    .map(|c| {
                        c.iter()
                            .map(|t| format!(" [chamou {} args={}]", t.function.name, truncate(&t.function.arguments, 120)))
                            .collect::<String>()
                    })
                    .unwrap_or_default();
                format!("{:?}: {}{}", m.role, truncate(m.text(), 900), calls)
            })
            .collect::<Vec<_>>()
            .join("
---
");
        if self.endpoint.is_none() {
            self.ensure_endpoint().await?;
        }
        let (ep, model) = match &self.ctx.cfg.roles.fast {
            Some(f) => self
                .ctx
                .router
                .resolve(f)
                .await
                .unwrap_or_else(|_| self.endpoint.clone().unwrap()),
            None => self.endpoint.clone().unwrap(),
        };
        let sys = concat!(
            "Você é um compactador de contexto para um agente de código. Produza um resumo ESTRUTURADO e DETALHADO o suficiente para continuar o trabalho sem perder informação relevante.
",
            "Inclua obrigatoriamente estas seções (use títulos curtos):
",
            "1) Objetivo do usuário
",
            "2) Decisões e restrições importantes
",
            "3) Arquivos e caminhos tocados (criados/editados/lidos) — liste paths quando aparecerem
",
            "4) Comandos/ações relevantes executadas (resuma resultados-chave)
",
            "5) Estado atual (o que já está feito)
",
            "6) Pendências e próximos passos claros
",
            "7) Erros/problemas encontrados e como foram tratados (se houver)
",
            "Regras: seja factual, não invente. Preserve nomes de arquivos, comandos e trechos de erro importantes. Máximo 500 palavras. Português."
        );
        let req = vec![
            Message::system(sys),
            Message::user(truncate(&old, self.context_window())),
        ];
        let mut cparams = crate::llm::GenParams::simple(0.2);
        cparams.presence_penalty = self.ctx.cfg.presence_penalty_for(&model, &ep.name);
        let r = ep
            .chat(&model, &req, &[], &cparams, |_| {})
            .await?;
        let resumes_with_assistant = self
            .messages
            .get(cut)
            .map(|m| m.role == Role::Assistant)
            .unwrap_or(false);
        // se o pedido atual do usuário ficou no trecho resumido, mantém o texto original
        // junto do resumo: a meta (ex.: "gere o .xlsx novo") não pode se perder na compactação
        let latest_user = self.messages.iter().rposition(|m| {
            m.role == Role::User && !m.text().starts_with("<tool_result") && !m.text().trim().is_empty()
        });
        let pinned = latest_user
            .filter(|&i| i < cut)
            .map(|i| {
                format!(
                    "\n\n[Pedido do usuário que originou esta tarefa — mantenha o objetivo e o entregável:]\n{}",
                    truncate(self.messages[i].text(), 1500)
                )
            })
            .unwrap_or_default();
        let mut rest = self.messages.split_off(cut);
        let summary = format!("[Resumo automático do histórico (compactação)]
{}{}", r.content, pinned);
        self.messages = if resumes_with_assistant {
            // o trecho mantido já começa pelo assistente (continuação de ferramentas): sem "Entendido" no meio
            vec![Message::user(summary)]
        } else {
            vec![
                Message::user(summary),
                Message::assistant("Entendido. Vou continuar a partir deste resumo, mantendo o contexto essencial.", None),
            ]
        };
        self.messages.append(&mut rest);
        let _ = self.ctx.events.send(AgentEvent::Info {
            message: format!(
                "compactação automática realizada (contexto >= {}%)",
                (ratio * 100.0).round() as u32
            ),
        });
        Ok(true)
    }

    /// Executa um turno completo: chama o modelo e as ferramentas até o modelo responder sem pedir ferramentas.
    pub async fn run(&mut self, user_input: &str) -> Result<String> {
        self.cancel.store(false, Ordering::SeqCst);
        self.blocked_tools.clear();
        // pedido de documento nesta tarefa: guarda o tipo para cobrar a entrega no fim
        let mut deliverable_probe = detect_deliverable(user_input);
        if deliverable_probe.is_none() && looks_like_continuation(user_input) {
            deliverable_probe = self
                .messages
                .iter()
                .rev()
                .filter(|m| m.role == Role::User)
                .take(3)
                .find_map(|m| detect_deliverable(m.text()));
        }
        self.ensure_endpoint().await?;
        let vis_off = self.ctx.vision_off.load(Ordering::Relaxed);
        if (!self.ctx.cfg.roles.vision_enabled || vis_off)
            && regex::Regex::new(r"(?i)\.(png|jpe?g|webp|gif|bmp)\b").unwrap().is_match(user_input)
            && self.ctx.depth == 0
        {
            let _ = self.ctx.events.send(AgentEvent::Info {
                message: if vis_off {
                    "visão desligada nesta conversa: imagens não serão analisadas (ligue no botão Visão do chat)".into()
                } else {
                    "a visão está desativada: imagens não serão analisadas (ative em Ajustes › Papéis ou com /vision on)".into()
                },
            });
        }
        let user_input = self.attach_image_descriptions(user_input).await;
        let user_input = self.attach_notebook_context(user_input).await;
        self.messages.push(Message::user(user_input));
        let mut xml = self.tool_format() == "xml";
        if xml && self.ctx.depth == 0 {
            let _ = self.ctx.events.send(AgentEvent::Info { message: "ferramentas no formato de prompt (o chat template deste modelo não aceita ferramentas nativas)".into() });
        }
        let mut params = crate::llm::GenParams::for_model_with_provider(
            &self.ctx.cfg,
            &self.model_id(),
            &self.provider_name(),
        );
        params.local = self
            .endpoint
            .as_ref()
            .map(|(e, _)| {
                e.device.is_some()
                    || ["gguf", "lmstudio", "ollama", "llamacpp", "iamlink"].contains(&e.name.as_str())
                    || e.kind == "lmstudio"
                    || e.kind == "ollama"
            })
            .unwrap_or(false);
        let mut final_text = String::new();
        // últimas chamadas de ferramenta (assinatura + resultado) para detectar repetição em laço
        let mut recent_tools: VecDeque<u64> = VecDeque::new();
        // instruções extras para os próximos turnos (laço detectado / entrega forçada)
        let mut directives: Vec<String> = Vec::new();
        let deliverable = deliverable_probe
            .filter(|d| self.tool_specs().iter().any(|t| t.name == d.tool));
        let mut delivered = false;
        let mut tool_steps = 0usize;
        let mut deliverable_forced = false;
        let mut deliverable_forced_turns = 0usize;
        for _turn in 0..self.ctx.cfg.max_turns {
            if self.cancel.load(Ordering::SeqCst) {
                bail!("interrompido");
            }
            // pasta principal pode ter mudado (ferramenta folders ou /pasta no chat)
            if let Ok(f) = self.ctx.folders.lock() {
                if !f.main.as_os_str().is_empty() && f.main != self.ctx.cwd {
                    self.ctx.cwd = f.main.clone();
                }
            }
            self.prune_old_tool_results();
            // a compactação pode chamar o modelo: também precisa parar na hora se o usuário mandar
            let cancel_compact = self.cancel.clone();
            let compacted = {
                let fut = self.compact(false);
                tokio::select! {
                    r = fut => r.unwrap_or(false),
                    _ = wait_cancel(cancel_compact) => bail!("interrompido"),
                }
            };
            let _ = compacted;
            self.ensure_fits().await?;
            let (ep, model) = self.endpoint.clone().unwrap();
            // Entrega pendente: depois de muitos passos de exploração, tira as ferramentas
            // de leitura/execução e obriga o modelo a usar a ferramenta de entrega.
            if let Some(d) = deliverable {
                if !delivered && !deliverable_forced && tool_steps >= DELIVERABLE_STEP_LIMIT {
                    deliverable_forced = true;
                    for t in EXPLORATION_TOOLS {
                        if !self.blocked_tools.iter().any(|b| b == t) {
                            self.blocked_tools.push((*t).to_string());
                        }
                    }
                    let msg = format!(
                        "[IAM] exploração encerrada após {} passos: as ferramentas de leitura/execução foram desativadas. \
                         O entregável {} ainda não foi criado. Chame {} agora e conclua; não tente explorar mais.",
                        tool_steps, d.label, d.tool
                    );
                    directives.push(msg.clone());
                    let _ = self.ctx.events.send(AgentEvent::Info { message: msg });
                }
                if deliverable_forced && !delivered {
                    deliverable_forced_turns += 1;
                    if deliverable_forced_turns > DELIVERABLE_FORCE_TURNS {
                        bail!(
                            "não consegui entregar {} após {} passos de exploração e {} tentativas com a entrega forçada. \
                             A conversa foi salva; tente dividir a tarefa ou usar outro modelo.",
                            d.label, tool_steps, DELIVERABLE_FORCE_TURNS
                        );
                    }
                }
            }
            // chamadas de ferramenta com JSON quebrado no histórico (resposta cortada) fazem o
            // llama-server recusar a conversa inteira com HTTP 500: troca os argumentos por {}
            for m in self.messages.iter_mut() {
                if let Some(calls) = m.tool_calls.as_mut() {
                    for c in calls.iter_mut() {
                        if serde_json::from_str::<Value>(&c.function.arguments).is_err()
                            && serde_json::from_str::<Value>(&repair_json(&c.function.arguments)).is_err()
                        {
                            c.function.arguments = "{}".into();
                        }
                    }
                }
            }
            let mut sys_prompt = self.system_prompt();
            if let Some(d) = deliverable {
                sys_prompt.push_str(&format!(
                    "\n# Entrega obrigatória desta tarefa\nO usuário pediu {}. Gere o arquivo com a ferramenta {} \
                     (não monte o arquivo final com openpyxl/python) e informe o caminho salvo no final. \
                     Para bases grandes, use um CSV/JSON/XLSX com cabeçalho e passe em rows_from — \
                     a skill {} tem o esquema. Inclua no MESMO spec do {} as abas de dados e resumo que o painel \
                     referencia; o painel não cria dados sozinho, e cada aba pedida precisa ser criada. Não referencie \
                     CSVs temporários que possam não existir: se precisar, extraia de novo antes. Não fique só explorando \
                     os dados de entrada.\n",
                    d.label, d.tool, d.skill, d.tool
                ));
            }
            for dir in &directives {
                sys_prompt.push_str("\n\n");
                sys_prompt.push_str(dir);
            }
            let mut msgs = vec![Message::system(sys_prompt)];
            msgs.extend(self.messages.iter().cloned());
            let est = estimate_tokens(&msgs)
                + if xml {
                    0
                } else {
                    self.tool_specs()
                        .iter()
                        .map(|t| (t.description.len() + t.parameters.to_string().len()) / 4 + 10)
                        .sum::<usize>()
                };
            let win = self.context_window();
            if _turn == 0 && self.ctx.depth == 0 {
                let sys_t = msgs[0].text().len() / 4;
                let specs = self.tool_specs();
                let tools_t = if xml { 0 } else { Self::specs_tokens(&specs) };
                let n_mcp = specs.iter().filter(|s| s.name.starts_with("mcp__")).count();
                if sys_t + tools_t > win * 3 / 10 {
                    let _ = self.ctx.events.send(AgentEvent::Info {
                        message: format!(
                            "uso fixo do contexto: instruções ~{sys_t} tokens + ferramentas ~{tools_t} tokens ({} ferramentas, {n_mcp} de MCP) de {win}. Para sobrar mais espaço: desative conectores que não usa, aumente o contexto do modelo ou use tool_profile = \"core\".",
                            specs.len()
                        ),
                    });
                }
            }
            let _ = est;
            let tools: Vec<Value> = if xml {
                vec![]
            } else {
                self.tool_specs().iter().map(|t| t.to_openai()).collect()
            };
            let ev = self.ctx.events.clone();
            let cancel = self.cancel.clone();
            // métricas ao vivo: fase, progresso do prompt, tokens gerados (estimados) e velocidade
            let cpt = self.chars_per_token.max(1.0);
            let t_call = std::time::Instant::now();
            let mut st_phase = "prompt";
            let (mut pdone, mut ptotal, mut pcache) = (0u64, 0u64, 0u64);
            let mut gen_chars = 0usize;
            let mut t_first: Option<std::time::Instant> = None;
            let mut think_ms = 0u64;
            let mut t_think: Option<std::time::Instant> = None;
            let mut last_emit = std::time::Instant::now() - std::time::Duration::from_secs(1);
            let top = self.ctx.depth == 0;
            let mut partial = String::new();
            let resp = {
                let fut = ep.chat(&model, &msgs, &tools, &params, |d| {
                    if let Delta::Text(t) = &d {
                        partial.push_str(t);
                    }
                    if cancel.load(Ordering::SeqCst) {
                        // não manda mais eventos para a tela, mas segue contando o texto parcial
                        return;
                    }
                    let mut force = false;
                    let new_phase = match &d {
                        Delta::Text(t) => {
                            gen_chars += t.len();
                            let _ = ev.send(AgentEvent::Text {
                                delta: t.to_string(),
                            });
                            "writing"
                        }
                        Delta::Reasoning(t) => {
                            gen_chars += t.len();
                            let _ = ev.send(AgentEvent::Reasoning {
                                delta: t.to_string(),
                            });
                            "thinking"
                        }
                        Delta::ToolArgs(n) => {
                            gen_chars += n;
                            "tool"
                        }
                        Delta::Prompt(a, b, c) => {
                            (pdone, ptotal, pcache) = (*a, *b, *c);
                            force = true;
                            "prompt"
                        }
                    };
                    if new_phase != "prompt" && t_first.is_none() {
                        t_first = Some(std::time::Instant::now());
                    }
                    if new_phase != st_phase {
                        if st_phase == "thinking" {
                            if let Some(t) = t_think.take() {
                                think_ms += t.elapsed().as_millis() as u64;
                            }
                        }
                        if new_phase == "thinking" {
                            t_think = Some(std::time::Instant::now());
                        }
                        st_phase = new_phase;
                        force = true;
                    }
                    if top && (force || last_emit.elapsed() > std::time::Duration::from_millis(300)) {
                        last_emit = std::time::Instant::now();
                        let toks = (gen_chars as f64 / cpt) as u64;
                        let gen_s = t_first.map(|t| t.elapsed().as_secs_f64()).unwrap_or(0.0);
                        let live_think = t_think.map(|t| t.elapsed().as_millis() as u64).unwrap_or(0);
                        let _ = ev.send(AgentEvent::Stats {
                            phase: st_phase.to_string(),
                            prompt_done: pdone,
                            prompt_total: ptotal,
                            prompt_cache: pcache,
                            gen_tokens: toks,
                            tps: if gen_s > 0.5 { toks as f64 / gen_s } else { 0.0 },
                            think_ms: think_ms + live_think,
                            elapsed_ms: t_call.elapsed().as_millis() as u64,
                        });
                    }
                });
                // o botão Parar (Esc) derruba a chamada na hora, fechando a conexão com o provedor
                tokio::select! {
                    r = fut => Some(r),
                    _ = wait_cancel(cancel.clone()) => None,
                }
            };
            let resp = match resp {
                Some(r) => r,
                None => {
                    let txt = strip_think(&partial);
                    if !txt.trim().is_empty() {
                        self.messages.push(Message::assistant(txt, None));
                    }
                    bail!("interrompido");
                }
            };
            if self.cancel.load(Ordering::SeqCst) {
                let txt = strip_think(&partial);
                if !txt.trim().is_empty() {
                    self.messages.push(Message::assistant(txt, None));
                }
                bail!("interrompido");
            }
            if let Some(t) = t_think.take() {
                think_ms += t.elapsed().as_millis() as u64;
            }
            let mut resp = match resp {
                Ok(r) => r,
                Err(e)
                    if !xml && {
                        let t = e.to_string().to_lowercase();
                        t.contains("support tools")
                            || t.contains("tools are not supported")
                            || t.contains("tool_choice")
                            || t.contains("does not support tool")
                    } =>
                {
                    // servidor/modelo sem suporte a ferramentas nativas: refaz no formato de prompt
                    let _ = self.ctx.events.send(AgentEvent::Info {
                        message:
                            "o modelo não aceita ferramentas nativas; usando o formato de prompt"
                                .into(),
                    });
                    self.tool_fmt = Some("xml".into());
                    xml = true;
                    continue;
                }
                Err(e) => {
                    crate::logging::error(&format!("chat {model} via {}", ep.name), &e);
                    return Err(e);
                }
            };
            if resp.prompt_tokens == 0 {
                resp.prompt_tokens = self.tok(msgs.iter().map(msg_chars).sum()) as u64;
            } else {
                // calibra caracteres/token com a contagem real do servidor
                let chars: usize = msgs.iter().map(msg_chars).sum::<usize>()
                    + tools.iter().map(|t| t.to_string().len()).sum::<usize>();
                let real = (chars as f64 / resp.prompt_tokens as f64).clamp(1.8, 5.5);
                self.chars_per_token = self.chars_per_token * 0.3 + real * 0.7;
            }
            self.last_real = Some(resp.prompt_tokens + resp.completion_tokens);
            let _ = self.ctx.events.send(AgentEvent::Usage {
                prompt_tokens: resp.prompt_tokens,
                completion_tokens: resp.completion_tokens,
                tokens_per_sec: resp.tokens_per_sec,
                seconds: resp.seconds,
                context_window: self.context_window() as u64,
                draft_accepted: resp.draft_accepted,
                ttft: resp.ttft,
                prompt_ms: resp.prompt_ms,
                prompt_per_sec: resp.prompt_per_sec,
                think_ms,
                cached_tokens: resp.cached_tokens,
            });
            let mut logd = serde_json::json!({
                "agent": self.ctx.agent_name, "model": model, "provider": ep.name,
                "prompt_tokens": resp.prompt_tokens, "cached_tokens": resp.cached_tokens, "prompt_ms": resp.prompt_ms, "completion_tokens": resp.completion_tokens,
                "seconds": resp.seconds, "ttft": resp.ttft, "tokens_per_sec": resp.tokens_per_sec,
                "draft_accepted": resp.draft_accepted, "draft_total": resp.draft_total,
                "tool_calls": resp.tool_calls.iter().map(|c| c.function.name.clone()).collect::<Vec<_>>(),
                "finish": resp.finish_reason,
            });
            if crate::logging::debug_enabled() {
                logd["messages"] = serde_json::to_value(&msgs).unwrap_or_default();
                logd["response"] = serde_json::json!(resp.content);
                logd["reasoning"] = serde_json::json!(resp.reasoning);
            }
            crate::logging::log("request", logd);
            // modelos que escrevem <tool_call> no texto (Qwen/Hermes) mesmo no modo nativo
            if resp.tool_calls.is_empty() && resp.content.contains("<tool_call>") {
                let (clean, calls) = parse_xml_calls(&resp.content);
                resp.tool_calls = calls;
                resp.content = clean;
            }
            // formato dos modelos Llama: a resposta inteira é um JSON {"name": ..., "parameters": ...}
            if resp.tool_calls.is_empty() {
                let names: Vec<String> = self.tool_specs().iter().map(|t| t.name.clone()).collect();
                if let Some(calls) = parse_bare_json_calls(&resp.content, &names) {
                    resp.tool_calls = calls;
                    resp.content.clear();
                }
            }
            // resposta cortada pelo limite de tokens no meio de uma ferramenta: não executa o pedaço,
            // explica ao modelo e aumenta o limite para a próxima tentativa
            let cut = resp.finish_reason.as_deref() == Some("length");
            let broken: Vec<usize> = resp
                .tool_calls
                .iter()
                .enumerate()
                .filter(|(_, c)| {
                    serde_json::from_str::<Value>(&c.function.arguments).is_err()
                        && serde_json::from_str::<Value>(&repair_json(&c.function.arguments)).is_err()
                })
                .map(|(i, _)| i)
                .collect();
            if !broken.is_empty() && (cut || broken.len() == resp.tool_calls.len()) {
                let lim = params.max_tokens.unwrap_or(8192);
                let room = self.context_window().saturating_sub(resp.prompt_tokens as usize + 1024) as u32;
                let novo = (lim * 2).min(32768).min(room.max(lim));
                let chars: usize = broken.iter().map(|&i| resp.tool_calls[i].function.arguments.len()).sum();
                let names: Vec<String> = broken.iter().map(|&i| resp.tool_calls[i].function.name.clone()).collect();
                let _ = self.ctx.events.send(AgentEvent::Info {
                    message: format!(
                        "a resposta foi cortada no limite de {lim} tokens no meio de {} (~{chars} caracteres){}; pedindo ao modelo para dividir em partes",
                        names.join(", "),
                        if novo > lim { format!(", limite aumentado para {novo}") } else { String::new() }
                    ),
                });
                if novo > lim {
                    params.max_tokens = Some(novo);
                }
                let mut calls = resp.tool_calls.clone();
                for &i in &broken {
                    calls[i].function.arguments = "{}".into();
                }
                self.messages.push(Message::assistant(strip_think(&resp.content), if xml { None } else { Some(calls.clone()) }));
                let note = format!(
                    "ERRO: sua resposta foi cortada no limite de {lim} tokens enquanto você escrevia os argumentos de {} (~{chars} caracteres) e NADA foi executado. \
                     Escreva arquivos grandes em partes de no máximo ~150 linhas: a primeira com write_file normal e as seguintes com write_file e \"append\": true. \
                     Prefira código mais enxuto (sem comentários longos).",
                    names.join(", ")
                );
                if xml {
                    self.messages.push(Message::user(note));
                } else {
                    for c in &calls {
                        self.messages.push(Message::tool(c.id.clone(), c.function.name.clone(), note.clone()));
                    }
                }
                continue;
            }
            // remove <think>…</think> do histórico (economiza contexto)
            let content = strip_think(&resp.content);
            let calls = resp.tool_calls.clone();
            self.messages.push(Message::assistant(
                content.clone(),
                if calls.is_empty() || xml {
                    None
                } else {
                    Some(calls.clone())
                },
            ));
            if calls.is_empty() {
                final_text = content;
                break;
            }
            let mut xml_results = String::new();
            let n_calls = calls.len();
            // vários "braços": leituras, buscas e subagentes independentes rodam ao mesmo tempo
            let parallel = n_calls > 1 && calls.iter().all(|c| self.parallel_safe(&c.function.name));
            let note = "Ação interrompida pelo usuário antes de executar.";
            let all_calls = calls.clone();
            // fecha um cartão de ferramenta que foi abortado no meio para não ficar "rodando" na tela
            let abort_card = |id: &str, name: &str, out: &str| {
                let _ = self.ctx.events.send(AgentEvent::ToolEnd {
                    id: id.to_string(),
                    ms: 0,
                    name: name.to_string(),
                    output: out.to_string(),
                    is_error: true,
                    agent: self.ctx.agent_name.clone(),
                });
            };
            let mut results: Vec<(String, bool)> = Vec::with_capacity(n_calls);
            if parallel {
                let joined = {
                    let futs = futures::future::join_all(calls.iter().map(|c| self.exec_tool(c)));
                    tokio::select! {
                        r = futs => Some(r),
                        _ = wait_cancel(cancel.clone()) => None,
                    }
                };
                match joined {
                    Some(r) => results = r,
                    None => {
                        for c in &calls {
                            abort_card(&c.id, &c.function.name, note);
                            if xml {
                                xml_results.push_str(&format!(
                                    "<tool_result name=\"{}\">\n{}\n</tool_result>\n",
                                    c.function.name, note
                                ));
                            } else {
                                self.messages.push(Message::tool(&c.id, &c.function.name, note));
                            }
                        }
                        if xml {
                            self.messages.push(Message::user(xml_results));
                        }
                        bail!("interrompido");
                    }
                }
            }
            for (i, call) in calls.into_iter().enumerate() {
                if self.cancel.load(Ordering::SeqCst) {
                    for c in &all_calls[i..] {
                        if xml {
                            xml_results.push_str(&format!(
                                "<tool_result name=\"{}\">\n{}\n</tool_result>\n",
                                c.function.name, note
                            ));
                        } else {
                            self.messages.push(Message::tool(&c.id, &c.function.name, note));
                        }
                    }
                    if xml {
                        self.messages.push(Message::user(xml_results));
                    }
                    bail!("interrompido");
                }
                let (out, is_err) = if parallel {
                    std::mem::take(&mut results[i])
                } else {
                    let ran = {
                        let fut = self.exec_tool(&call);
                        tokio::select! {
                            r = fut => Some(r),
                            _ = wait_cancel(cancel.clone()) => None,
                        }
                    };
                    match ran {
                        Some(x) => x,
                        None => {
                            abort_card(&call.id, &call.function.name, note);
                            for c in &all_calls[i..] {
                                if xml {
                                    xml_results.push_str(&format!(
                                        "<tool_result name=\"{}\">\n{}\n</tool_result>\n",
                                        c.function.name, note
                                    ));
                                } else {
                                    self.messages.push(Message::tool(&c.id, &c.function.name, note));
                                }
                            }
                            if xml {
                                self.messages.push(Message::user(xml_results));
                            }
                            bail!("interrompido");
                        }
                    }
                };
                let mut out = self.fit_tool_output(out, n_calls - i);
                // laço do modelo: mesma chamada, mesmos argumentos e mesmo resultado repetidos
                let sig = tool_fingerprint(&call.function.name, &call.function.arguments, &out);
                let repeats = recent_tools.iter().filter(|s| **s == sig).count();
                if repeats == 1 {
                    let blocked_name = call.function.name.clone();
                    let recovery = if let Some(d) = deliverable {
                        if blocked_name == d.tool {
                            "O entregável já pode ter sido criado; finalize a resposta com o que tem.".to_string()
                        } else {
                            format!("Use {} para entregar {} agora.", d.tool, d.label)
                        }
                    } else {
                        "Mude a abordagem, corrija o erro ou siga com o que tem.".to_string()
                    };
                    out.push_str(&format!(
                        "\n\n[aviso do IAM: você já fez exatamente esta mesma chamada e recebeu o mesmo resultado. \
                         A ferramenta '{}' foi desativada nesta execução para evitar laço; não a chame de novo. {}]",
                        blocked_name, recovery
                    ));
                    if !self.blocked_tools.iter().any(|b| b == &blocked_name) {
                        self.blocked_tools.push(blocked_name.clone());
                        let msg = format!(
                            "[IAM] repetição idêntica de '{}': ferramenta desativada nesta execução. {}",
                            blocked_name, recovery
                        );
                        directives.push(msg.clone());
                        let _ = self.ctx.events.send(AgentEvent::Info { message: msg });
                    }
                }
                tool_steps += 1;
                if let Some(d) = deliverable {
                    if call.function.name == d.tool && !is_err {
                        delivered = true;
                    }
                    if !delivered && tool_steps >= 8 && (tool_steps - 8) % 6 == 0 {
                        out.push_str(&format!(
                            "\n\n[lembrete do IAM: o usuário pediu {} e o arquivo ainda não foi criado com {}. \
                             Pare de explorar agora e chame a ferramenta {}. Para muitas linhas, salve um CSV/JSON \
                             com cabeçalho e use rows_from. Se faltar algum dado, entregue o que já tem.]",
                            d.label, d.tool, d.tool
                        ));
                    }
                }
                if xml {
                    xml_results.push_str(&format!(
                        "<tool_result name=\"{}\">\n{}\n</tool_result>\n",
                        call.function.name, out
                    ));
                } else {
                    let _ = is_err;
                    self.messages
                        .push(Message::tool(&call.id, &call.function.name, out));
                }
                recent_tools.push_back(sig);
                if recent_tools.len() > 16 {
                    recent_tools.pop_front();
                }
                if repeats >= 2 {
                    if xml {
                        self.messages.push(Message::user(xml_results));
                    }
                    bail!(
                        "interrompi o laço: o modelo repetiu a chamada '{}' com o mesmo resultado 3 vezes. \
                         A conversa foi salva até aqui; tente reformular o pedido, pedir para dividir a tarefa \
                         ou usar um modelo maior.",
                        call.function.name
                    );
                }
            }
            if xml {
                self.messages.push(Message::user(xml_results));
            }
        }
        if let Some(d) = deliverable {
            if !delivered {
                let _ = self.ctx.events.send(AgentEvent::Info {
                    message: format!(
                        "Atenção: o pedido era {} e a ferramenta {} não foi usada nesta resposta. \
                         Se o arquivo ainda não foi gerado, peça para gerar agora (ex.: \"gere o .xlsx com create_xlsx\").",
                        d.label, d.tool
                    ),
                });
            }
        }
        Ok(final_text)
    }

    async fn exec_tool(&self, call: &ToolCall) -> (String, bool) {
        let name = call.function.name.as_str();
        let agent = self.ctx.agent_name.clone();
        let started = std::time::Instant::now();
        let _ = self.ctx.events.send(AgentEvent::ToolStart {
            id: call.id.clone(),
            name: name.into(),
            args: call.function.arguments.clone(),
            agent: agent.clone(),
        });
        if self.blocked_tools.iter().any(|b| b == name) {
            let msg = format!(
                "[IAM] a ferramenta '{}' foi desativada nesta execução por repetição; use outra abordagem.",
                name
            );
            let _ = self.ctx.events.send(AgentEvent::ToolEnd {
                id: call.id.clone(),
                ms: 0,
                name: name.into(),
                output: msg.clone(),
                is_error: true,
                agent,
            });
            return (msg, true);
        }
        let args: Value = match serde_json::from_str(&call.function.arguments) {
            Ok(v) => v,
            Err(e) => {
                // tenta reparar JSON comum de modelos locais (aspas simples, vírgula sobrando)
                match serde_json::from_str(&repair_json(&call.function.arguments)) {
                    Ok(v) => v,
                    Err(_) => {
                        let msg =
                            format!("argumentos JSON inválidos: {e}. Envie um objeto JSON válido.");
                        let _ = self.ctx.events.send(AgentEvent::ToolEnd {
                            id: call.id.clone(),
                            ms: 0,
                            name: name.into(),
                            output: msg.clone(),
                            is_error: true,
                            agent,
                        });
                        return (msg, true);
                    }
                }
            }
        };
        let result: Result<String> = if name.starts_with("mcp__") {
            let mcp_tool = McpToolShim;
            match check_permission(&self.ctx, &mcp_tool, name, &args).await {
                Decision::Allow => self.ctx.mcp.call(name, args).await.and_then(|(o, err)| {
                    if err {
                        Err(anyhow::anyhow!(o))
                    } else {
                        Ok(o)
                    }
                }),
                Decision::Deny(why) => Err(anyhow::anyhow!(why)),
            }
        } else if let Some(t) = self.tools.iter().find(|t| t.spec().name == name) {
            match check_permission(&self.ctx, t.as_ref(), name, &args).await {
                Decision::Allow => t.run(args, &self.ctx).await,
                Decision::Deny(why) => Err(anyhow::anyhow!(why)),
            }
        } else {
            Err(anyhow::anyhow!(
                "ferramenta '{name}' não existe. Ferramentas disponíveis: {}",
                self.tool_specs()
                    .iter()
                    .map(|t| t.name.clone())
                    .collect::<Vec<_>>()
                    .join(", ")
            ))
        };
        let (out, is_err) = match result {
            Ok(o) => {
                // no máximo ~15% da janela por resultado (e nunca mais de 30 mil caracteres)
                let lim = (self.context_window() * 4 * 15 / 100).clamp(4000, 30000);
                if o.len() > lim {
                    (
                        format!(
                            "{}\n[… saída cortada: {} de {} caracteres. Peça um trecho específico (offset/linhas, grep) se precisar do resto]",
                            truncate(&o, lim),
                            lim,
                            o.len()
                        ),
                        false,
                    )
                } else {
                    (o, false)
                }
            }
            Err(e) => (format!("ERRO: {e:#}"), true),
        };
        crate::logging::log(
            "tool",
            serde_json::json!({"agent": agent, "name": name, "ms": started.elapsed().as_millis() as u64, "error": is_err,
                "args": truncate(&call.function.arguments, if crate::logging::debug_enabled() { 20000 } else { 400 }),
                "output": if is_err || crate::logging::debug_enabled() { truncate(&out, 4000) } else { String::new() }}),
        );
        let _ = self.ctx.events.send(AgentEvent::ToolEnd {
            id: call.id.clone(),
            ms: started.elapsed().as_millis() as u64,
            name: name.into(),
            output: out.clone(),
            is_error: is_err,
            agent,
        });
        (out, is_err)
    }
}

struct McpToolShim;
#[async_trait::async_trait]
impl Tool for McpToolShim {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "mcp".into(),
            description: String::new(),
            parameters: Value::Null,
        }
    }
    fn category(&self) -> crate::tools::Category {
        crate::tools::Category::Mcp
    }
    async fn run(&self, _: Value, _: &ToolCtx) -> Result<String> {
        unreachable!()
    }
}

pub fn strip_think(s: &str) -> String {
    let re = regex::Regex::new(r"(?s)<think>.*?</think>").unwrap();
    re.replace_all(s, "").trim().to_string()
}

pub fn parse_xml_calls(s: &str) -> (String, Vec<ToolCall>) {
    let re = regex::Regex::new(r"(?s)<tool_call>\s*(.*?)\s*</tool_call>").unwrap();
    let mut calls = vec![];
    for c in re.captures_iter(s) {
        let raw = c[1]
            .trim()
            .trim_start_matches("```json")
            .trim_start_matches("```")
            .trim_end_matches("```")
            .trim();
        let v: Value = serde_json::from_str(raw)
            .or_else(|_| serde_json::from_str(&repair_json(raw)))
            .unwrap_or(Value::Null);
        if let Some(name) = v["name"].as_str() {
            let args = v
                .get("arguments")
                .or_else(|| v.get("parameters"))
                .cloned()
                .unwrap_or(serde_json::json!({}));
            calls.push(ToolCall {
                id: format!("call_{}", &uuid::Uuid::new_v4().simple().to_string()[..12]),
                kind: "function".into(),
                function: FunctionCall {
                    name: name.into(),
                    arguments: if args.is_string() {
                        args.as_str().unwrap().to_string()
                    } else {
                        args.to_string()
                    },
                },
            });
        }
    }
    (re.replace_all(s, "").trim().to_string(), calls)
}

/// Chamadas no estilo Llama 3: o texto todo é um (ou vários) JSON {"name": "...", "parameters"|"arguments": {...}}.
pub fn parse_bare_json_calls(content: &str, tool_names: &[String]) -> Option<Vec<ToolCall>> {
    let t = strip_think(content);
    let t = t
        .trim()
        .trim_start_matches("```json")
        .trim_start_matches("```")
        .trim_end_matches("```")
        .trim();
    if !t.starts_with('{') && !t.starts_with('[') {
        return None;
    }
    let v: Value = serde_json::from_str(t)
        .or_else(|_| serde_json::from_str(&repair_json(t)))
        .ok()?;
    let items = if let Value::Array(a) = v { a } else { vec![v] };
    let mut calls = vec![];
    for it in items {
        let name = it["name"].as_str()?;
        if !tool_names.iter().any(|n| n == name) {
            return None;
        }
        let args = it
            .get("arguments")
            .or_else(|| it.get("parameters"))
            .cloned()
            .unwrap_or(serde_json::json!({}));
        calls.push(ToolCall {
            id: format!("call_{}", &uuid::Uuid::new_v4().simple().to_string()[..12]),
            kind: "function".into(),
            function: FunctionCall {
                name: name.into(),
                arguments: if args.is_string() {
                    args.as_str().unwrap().to_string()
                } else {
                    args.to_string()
                },
            },
        });
    }
    (!calls.is_empty()).then_some(calls)
}

fn repair_json(s: &str) -> String {
    let t = s.trim();
    let re = regex::Regex::new(r",\s*([}\]])").unwrap();
    let t = re.replace_all(t, "$1").to_string();
    if !t.contains('"') && t.contains('\'') {
        return t.replace('\'', "\"");
    }
    t
}

/// Roda um subagente com contexto próprio e devolve o texto final.
pub async fn run_subagent(parent: &ToolCtx, def: Option<AgentDef>, prompt: &str) -> Result<String> {
    let mut ctx = parent.clone();
    ctx.depth += 1;
    ctx.agent_name = def
        .as_ref()
        .map(|d| d.name.clone())
        .unwrap_or_else(|| "general".into());
    ctx.todos = Default::default();
    let model = def
        .as_ref()
        .and_then(|d| d.model.clone())
        .or_else(|| parent.cfg.roles.subagent.clone())
        .unwrap_or_else(|| parent.model.clone());
    let mut a = Agent::new(ctx, model);
    if let Some(d) = &def {
        if let Some(t) = &d.tools {
            a.restrict_tools(t);
        }
        if !d.prompt.trim().is_empty() {
            a.system_override = Some(d.prompt.clone());
        }
    }
    let _ = parent.events.send(AgentEvent::Info {
        message: format!("subagente '{}' iniciado", a.ctx.agent_name),
    });
    let out = a.run(prompt).await?;
    Ok(if out.is_empty() {
        "(o subagente terminou sem relatório)".into()
    } else {
        out
    })
}


/// Descrição do sistema (calculada uma vez).
fn os_desc() -> &'static str {
    static D: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    D.get_or_init(crate::deps::os_description)
}
