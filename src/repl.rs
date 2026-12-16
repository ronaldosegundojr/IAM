//! Chat interativo no terminal (estilo Claude Code).

use crate::agent::Agent;
use crate::color::Stylize;
use crate::session::{self, Runtime};
use crate::tools::{Approval, Approver};
use crate::types::AgentEvent;
use anyhow::Result;
use async_trait::async_trait;
use std::io::Write;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, Mutex};

pub struct CliApprover {
    lock: Mutex<()>,
}

fn read_line() -> String {
    let mut s = String::new();
    let _ = std::io::stdin().read_line(&mut s);
    s.trim().to_string()
}

#[async_trait]
impl Approver for CliApprover {
    async fn approve(&self, req: &crate::tools::ApprovalReq) -> Approval {
        let _g = self.lock.lock().await;
        tokio::time::sleep(Duration::from_millis(80)).await;
        println!(
            "\n{} {} {}",
            "?".yellow().bold(),
            format!("Permitir {} ({}{}):", req.tool, req.act.label(), if req.outside { ", fora da pasta" } else { "" }).yellow(),
            req.detail.clone().white()
        );
        print!(
            "  {} ",
            "[s]im  [a] sempre nesta sessão  [u] autônomo (só pergunta criar/remover/baixar)  [l] livre  [n]ão >".dark_grey()
        );
        let _ = std::io::stdout().flush();
        let ans = tokio::task::spawn_blocking(read_line)
            .await
            .unwrap_or_default()
            .to_lowercase();
        match ans.as_str() {
            "s" | "sim" | "y" | "yes" | "" => Approval::Once,
            "a" | "sempre" | "always" => Approval::Always,
            "u" | "autonomo" | "autônomo" => Approval::Mode("autonomo".into()),
            "l" | "livre" | "yolo" => Approval::Mode("yolo".into()),
            _ => Approval::Deny,
        }
    }
    async fn ask(&self, q: &str, options: &[String]) -> String {
        let _g = self.lock.lock().await;
        tokio::time::sleep(Duration::from_millis(80)).await;
        println!("\n{} {}", "?".cyan().bold(), q.to_string().cyan());
        for (i, o) in options.iter().enumerate() {
            println!("  {}. {o}", i + 1);
        }
        print!("  > ");
        let _ = std::io::stdout().flush();
        let a = tokio::task::spawn_blocking(read_line)
            .await
            .unwrap_or_default();
        a.parse::<usize>()
            .ok()
            .and_then(|n| options.get(n.wrapping_sub(1)).cloned())
            .unwrap_or(a)
    }
}

pub struct Printer {
    in_reasoning: bool,
    tokens: (u64, u64),
    pub show_reasoning: bool,
    pub last: Option<(u64, u64, f64, Option<u64>)>, // contexto, janela, tok/s, draft aceitos
    gen: u64,
}

impl Printer {
    pub fn new(show_reasoning: bool) -> Self {
        Self {
            in_reasoning: false,
            tokens: (0, 0),
            show_reasoning,
            last: None,
            gen: 0,
        }
    }
    pub fn status_line(&mut self) -> Option<String> {
        let (ctx, win, tps, draft) = self.last.take()?;
        let k = |n: u64| {
            if n >= 1000 {
                format!("{:.1}k", n as f64 / 1000.0)
            } else {
                n.to_string()
            }
        };
        let pct = if win > 0 { ctx * 100 / win } else { 0 };
        let g = std::mem::take(&mut self.gen);
        Some(format!(
            "  contexto {}/{} ({}%) · sobram {} · {} tokens gerados · {:.1} tok/s{}",
            k(ctx),
            k(win),
            pct,
            k(win.saturating_sub(ctx)),
            k(g),
            tps,
            draft
                .map(|d| format!(" · draft aceitos {d}"))
                .unwrap_or_default()
        ))
    }
}

impl Printer {
    fn print(&mut self, ev: AgentEvent) {
        let mut out = std::io::stdout();
        match ev {
            AgentEvent::Text { delta } => {
                if self.in_reasoning {
                    println!();
                    self.in_reasoning = false;
                }
                print!("{delta}");
            }
            AgentEvent::Reasoning { delta } => {
                if !self.show_reasoning {
                    if !self.in_reasoning {
                        print!("{}", "\n✻ pensando…".dark_grey());
                        self.in_reasoning = true;
                    }
                    return;
                }
                if !self.in_reasoning {
                    print!("{}", "\n✻ pensando… ".dark_grey());
                    self.in_reasoning = true;
                }
                print!("{}", delta.dark_grey());
            }
            AgentEvent::ToolStart {
                name, args, agent, ..
            } => {
                self.in_reasoning = false;
                let short = crate::types::truncate(&args.replace('\n', " "), 160);
                let who = if agent == "main" {
                    String::new()
                } else {
                    format!("[{agent}] ")
                };
                println!(
                    "\n{} {}{}",
                    "●".cyan(),
                    who.magenta(),
                    format!("{name}({short})").cyan()
                );
            }
            AgentEvent::ToolEnd {
                output, is_error, ..
            } => {
                let lines: Vec<&str> = output.lines().take(6).collect();
                let more = output.lines().count().saturating_sub(6);
                for (i, l) in lines.iter().enumerate() {
                    let pre = if i == 0 { "  ⎿ " } else { "    " };
                    let l = crate::types::truncate(l, 200);
                    if is_error {
                        println!("{}{}", pre.dark_grey(), l.red());
                    } else {
                        println!("{}{}", pre.dark_grey(), l.dark_grey());
                    }
                }
                if more > 0 {
                    println!("    {}", format!("… +{more} linhas").dark_grey());
                }
            }
            AgentEvent::Progress { label, pct, phase } => {
                let w = 24usize;
                let f = ((pct * w as f64) as usize).min(w);
                print!(
                    "\r{}",
                    format!(
                        "  carregando {label} [{}{}] {:>3.0}% {phase}          ",
                        "█".repeat(f),
                        "░".repeat(w - f),
                        pct * 100.0
                    )
                    .dark_grey()
                );
                if pct >= 1.0 {
                    println!();
                }
            }
            AgentEvent::Info { message } => println!("{}", format!("· {message}").dark_grey()),
            AgentEvent::Folders { main, extra } => println!(
                "{}",
                format!("· pasta principal: {main}{}", if extra.is_empty() { String::new() } else { format!(" · extras: {}", extra.join(", ")) }).dark_grey()
            ),
            AgentEvent::Usage {
                prompt_tokens,
                completion_tokens,
                tokens_per_sec,
                context_window,
                draft_accepted,
                ..
            } => {
                self.tokens.0 = prompt_tokens;
                self.tokens.1 += completion_tokens;
                self.gen += completion_tokens;
                let prev_draft = self.last.and_then(|l| l.3);
                let d = match (prev_draft, draft_accepted) {
                    (Some(a), Some(b)) => Some(a + b),
                    (a, b) => a.or(b),
                };
                self.last = Some((
                    prompt_tokens + completion_tokens,
                    context_window,
                    tokens_per_sec,
                    d,
                ));
            }
            AgentEvent::Error { message } => println!("{}", message.red()),
            AgentEvent::Done
            | AgentEvent::Approval { .. }
            | AgentEvent::Question { .. }
            | AgentEvent::Stats { .. }
            | AgentEvent::ApprovalTimeout { .. } => {}
        }
        let _ = out.flush();
    }
}

pub async fn run_turn(
    agent: &mut Agent,
    rx: &mut mpsc::UnboundedReceiver<AgentEvent>,
    p: &mut Printer,
    input: &str,
) -> Result<String> {
    let cancel = agent.cancel.clone();
    let fut = agent.run(input);
    tokio::pin!(fut);
    let r = loop {
        tokio::select! {
            r = &mut fut => {
                while let Ok(ev) = rx.try_recv() { p.print(ev); }
                break r;
            }
            Some(ev) = rx.recv() => p.print(ev),
            _ = tokio::signal::ctrl_c() => {
                cancel.store(true, Ordering::SeqCst);
                println!("{}", "\n⏹ interrompendo…".yellow());
            }
        }
    };
    println!();
    r
}

fn help(rt: &Runtime) {
    println!("{}", "Comandos:".bold());
    for (c, d) in [
        (
            "/model [nome]",
            "mostra ou troca o modelo (provedor::modelo, modelo@dispositivo, gguf:nome)",
        ),
        (
            "/models",
            "lista modelos de todos os provedores, GGUFs e dispositivos do Link",
        ),
        ("/mode [ask|auto-edit|yolo|plan]", "modo de permissão"),
        ("/clear", "limpa o contexto (começa uma conversa nova)"),
        ("/compact", "resume o histórico para liberar contexto"),
        ("/vision [on|off]", "liga ou desliga a visão (análise de imagens e mmproj)"),
        ("/notebook [nome|off|add arquivos]", "RAG: anexa notebooks à conversa e adiciona fontes"),
        ("/context [tokens]", "mostra o contexto usado e o que sobra; com número, muda o tamanho da janela"),
        (
            "/skills  /agents  /tools  /mcp  /plugins",
            "lista recursos carregados",
        ),
        ("/todos", "lista de tarefas atual"),
        ("/resume", "retoma uma sessão salva"),
        (
            "/prompt [nome]  /prompts",
            "troca o pré-prompt (prompts em ~/.iam/prompts)",
        ),
        ("/system", "RAM, VRAM, CPU e memória usada pelos modelos"),
        (
            "/ps",
            "modelos carregados (LM Studio, Ollama, llama-server)",
        ),
        (
            "/load <modelo> [ctx] [gpu=auto|all|cpu|N] [moe=all|N] [vision=on|off|auto]  /unload [modelo|all]",
            "carrega/descarrega da memória",
        ),
        (
            "/search <termo>  /download <dono/repo> [quant]",
            "busca e baixa GGUF do Hugging Face",
        ),
        ("/logs [n]", "últimas linhas do log"),
        ("/<skill> [args]", "executa uma skill pelo nome"),
        ("/exit", "sair"),
    ] {
        println!("  {} {}", c.cyan(), d.dark_grey());
    }
    if !rt.resources.commands.is_empty() {
        println!("{}", "Comandos personalizados:".bold());
        for c in &rt.resources.commands {
            println!(
                "  {} {}",
                format!("/{}", c.name).cyan(),
                c.description.clone().dark_grey()
            );
        }
    }
}

pub async fn chat(rt: Runtime, model: String, mode: String, resume: Option<String>) -> Result<()> {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let approver: Arc<dyn Approver> = if mode == "yolo" {
        Arc::new(crate::tools::AutoApprove)
    } else {
        Arc::new(CliApprover {
            lock: Mutex::new(()),
        })
    };
    let mut agent = rt.agent(tx, approver, &model, &mode);
    let mut sid = uuid::Uuid::new_v4().simple().to_string()[..12].to_string();
    if let Some(r) = resume {
        let s = if r.is_empty() {
            session::list().into_iter().next()
        } else {
            session::load(&r)
        };
        if let Some(s) = s {
            println!(
                "{}",
                format!("retomando sessão {} — {}", s.id, s.title).dark_grey()
            );
            sid = s.id;
            agent.messages = s.messages;
            if model.is_empty() {
                agent.set_model(&s.model);
            }
        }
    }
    let mut p = Printer::new(rt.cfg.ui.show_reasoning);

    println!(
        "{}  {}",
        "IAM".bold().cyan(),
        format!("harness local de agentes · v{}", env!("CARGO_PKG_VERSION")).dark_grey()
    );
    println!(
        "{}",
        format!(
            "{} · {} skills · {} agentes · {} MCP · modo {} · /help",
            rt.cwd.display(),
            rt.resources.skills.len(),
            rt.resources.agents.len(),
            rt.mcp.clients.len(),
            mode
        )
        .dark_grey()
    );
    for (n, e) in rt.mcp.errors.iter() {
        println!("{}", format!("MCP {n}: {e}").yellow());
    }

    let mut rl = rustyline::DefaultEditor::new()?;
    let hist = crate::config::iam_home().join("history.txt");
    let _ = rl.load_history(&hist);
    loop {
        let m = *agent.ctx.mode.lock().await == "plan";
        let prompt = if m { "plano › " } else { "› " };
        let line = match rl.readline(prompt) {
            Ok(l) => l,
            Err(rustyline::error::ReadlineError::Interrupted) => continue,
            Err(_) => break,
        };
        let input = line.trim().to_string();
        if input.is_empty() {
            continue;
        }
        let _ = rl.add_history_entry(&input);
        let _ = rl.save_history(&hist);

        let mut to_send = input.clone();
        if let Some(cmd) = input.strip_prefix('/') {
            let (name, args) = cmd
                .split_once(' ')
                .map(|(a, b)| (a, b.trim()))
                .unwrap_or((cmd, ""));
            match name {
                "exit" | "quit" | "sair" => break,
                "help" | "ajuda" => {
                    help(&rt);
                    continue;
                }
                "clear" => {
                    agent.reset();
                    sid = uuid::Uuid::new_v4().simple().to_string()[..12].to_string();
                    println!("{}", "nova conversa".dark_grey());
                    continue;
                }
                "model" => {
                    if args.is_empty() {
                        println!(
                            "{}",
                            agent
                                .endpoint
                                .as_ref()
                                .map(|e| format!("{} ({})", e.1, e.0.name))
                                .unwrap_or_else(|| format!("(automático: '{}')", agent.model_spec))
                        );
                    } else {
                        agent.set_model(args);
                        println!("{}", format!("modelo: {args}").dark_grey());
                    }
                    continue;
                }
                "models" => {
                    crate::cli::print_models(&rt.cfg, &rt.router).await;
                    continue;
                }
                "mode" => {
                    if !args.is_empty() {
                        *agent.ctx.mode.lock().await = args.to_string();
                    }
                    println!("modo: {}", agent.ctx.mode.lock().await);
                    continue;
                }
                "context" | "contexto" | "ctx" => {
                    if !args.is_empty() {
                        let n = args
                            .trim()
                            .to_lowercase()
                            .replace('k', "000")
                            .parse::<usize>();
                        match n {
                            Ok(n) => match agent.set_context(n).await {
                                Ok(m) => println!("{}", m.green()),
                                Err(e) => println!("{}", e.to_string().red()),
                            },
                            Err(_) => println!("{}", "use /context 32768 (ou 32k)".red()),
                        }
                        continue;
                    }
                    let r = agent.context_report();
                    let k = |n: usize| format!("{:.1}k", n as f64 / 1000.0);
                    let pct = if r.window > 0 { r.used * 100 / r.window } else { 0 };
                    println!(
                        "  {} {} de {} ({pct}%) · {} livres",
                        "contexto".bold(),
                        k(r.used),
                        k(r.window),
                        k(r.free).green()
                    );
                    println!(
                        "  instruções {} · ferramentas {} · histórico {} ({} mensagens)",
                        k(r.system),
                        k(r.tools),
                        k(r.history),
                        r.messages
                    );
                    println!(
                        "  {} reservados para a resposta{}",
                        k(r.reserve),
                        r.last_real
                            .map(|n| format!(" · último pedido real: {}", k(n as usize)))
                            .unwrap_or_default()
                    );
                    println!(
                        "{}",
                        "  /clear limpa · /compact resume · /context 65536 muda a janela".dark_grey()
                    );
                    continue;
                }
                "notebook" | "nb" => {
                    let a = args.trim();
                    let cur = agent.ctx.notebooks.lock().unwrap().clone();
                    if a.is_empty() {
                        let all = crate::notebook::list();
                        if all.is_empty() {
                            println!("nenhum notebook. Crie com /notebook add <arquivos> ou iam nb add \"nome\" arquivos");
                        }
                        for m in all {
                            let on = cur.contains(&m.id);
                            println!(
                                "  {} {}  {} fontes",
                                if on { "●".green() } else { "○".dark_grey() },
                                m.name,
                                m.sources.len()
                            );
                        }
                        println!("{}", "/notebook <nome> anexa ou tira · /notebook off · /notebook add <arquivos ou pasta>".dark_grey());
                    } else if a == "off" {
                        agent.ctx.notebooks.lock().unwrap().clear();
                        println!("notebooks desanexados");
                    } else if let Some(rest) = a.strip_prefix("add ") {
                        let target = cur.first().cloned().unwrap_or_else(|| "Conversa no terminal".into());
                        let m = crate::notebook::create(&target)?;
                        for f in shell_words(rest) {
                            let p = agent.ctx.resolve(&f);
                            match crate::notebook::add_file(&m.id, &p, None, Some(&agent.ctx)).await {
                                Ok(s) => println!("  {}: {} trechos{}", s.name, s.chunks, s.note.map(|n| format!(" ({n})")).unwrap_or_default()),
                                Err(e) => println!("  {}", format!("{}: {e:#}", p.display()).red()),
                            }
                        }
                        let mut g = agent.ctx.notebooks.lock().unwrap();
                        if !g.contains(&m.id) {
                            g.push(m.id.clone());
                        }
                        println!("notebook \"{}\" anexado", m.name);
                    } else {
                        match crate::notebook::find(a) {
                            Ok(m) => {
                                let mut g = agent.ctx.notebooks.lock().unwrap();
                                if let Some(i) = g.iter().position(|x| *x == m.id) {
                                    g.remove(i);
                                    println!("notebook \"{}\" desanexado", m.name);
                                } else {
                                    g.push(m.id.clone());
                                    println!("notebook \"{}\" anexado: as respostas vão usar as fontes dele", m.name);
                                }
                            }
                            Err(e) => println!("{}", e.to_string().red()),
                        }
                    }
                    continue;
                }
                "vision" | "visao" | "visão" => {
                    let mut c = crate::config::Config::load_global()?;
                    match args.trim() {
                        "on" | "ligar" | "sim" => c.roles.vision_enabled = true,
                        "off" | "desligar" | "nao" | "não" => c.roles.vision_enabled = false,
                        "" => {}
                        _ => {
                            println!("{}", "use /vision on ou /vision off".red());
                            continue;
                        }
                    }
                    if !args.trim().is_empty() {
                        c.save()?;
                        let mut cur = (*agent.ctx.cfg).clone();
                        cur.roles.vision_enabled = c.roles.vision_enabled;
                        agent.ctx.cfg = std::sync::Arc::new(cur);
                    }
                    println!(
                        "visão {} · modelo de visão: {}{}",
                        if c.roles.vision_enabled { "ligada".green() } else { "desligada".yellow() },
                        c.roles.vision.clone().unwrap_or_else(|| "o próprio modelo principal".into()),
                        if args.trim().is_empty() { "" } else { " (vale para os próximos carregamentos; recarregue o modelo para liberar a memória do mmproj)" }
                    );
                    continue;
                }
                "compact" => {
                    match agent.compact(true).await {
                        Ok(true) => println!("{}", "histórico compactado".dark_grey()),
                        Ok(false) => println!("{}", "nada para compactar".dark_grey()),
                        Err(e) => println!("{}", e.to_string().red()),
                    }
                    continue;
                }
                "skills" => {
                    for s in &rt.resources.skills {
                        println!(
                            "  {} {}",
                            s.name.clone().cyan(),
                            crate::types::truncate(&s.description, 120).dark_grey()
                        );
                    }
                    continue;
                }
                "agents" => {
                    for a in &rt.resources.agents {
                        println!(
                            "  {} {}",
                            a.name.clone().cyan(),
                            crate::types::truncate(&a.description, 120).dark_grey()
                        );
                    }
                    continue;
                }
                "tools" => {
                    for t in agent.tool_specs() {
                        println!(
                            "  {} {}",
                            t.name.cyan(),
                            crate::types::truncate(&t.description, 100).dark_grey()
                        );
                    }
                    continue;
                }
                "mcp" => {
                    for c in rt.mcp.clients.iter() {
                        println!("  {} {} ferramentas", c.name.clone().green(), c.tools.len());
                    }
                    for (n, e) in rt.mcp.errors.iter() {
                        println!("  {} {}", n.clone().red(), e);
                    }
                    if rt.mcp.clients.is_empty() && rt.mcp.errors.is_empty() {
                        println!("  nenhum servidor MCP ativo (veja `iam mcp list`)");
                    }
                    continue;
                }
                "plugins" => {
                    for pl in &rt.resources.plugins {
                        println!(
                            "  {} {} {}",
                            if pl.enabled {
                                "●".green()
                            } else {
                                "○".dark_grey()
                            },
                            pl.name,
                            pl.description.clone().dark_grey()
                        );
                    }
                    continue;
                }
                "system" | "sistema" => {
                    crate::sysmon::print().await;
                    continue;
                }
                "prompts" => {
                    for (n, d, _) in crate::prompts::list(&rt.cwd) {
                        println!(
                            "  {}{} {}",
                            n.clone().cyan(),
                            if n == agent.prompt_name() { " ●" } else { "" },
                            d.dark_grey()
                        );
                    }
                    continue;
                }
                "prompt" => {
                    if args.is_empty() {
                        println!("pré-prompt: {}", agent.prompt_name());
                    } else {
                        agent.prompt = Some(args.to_string());
                        println!("{}", format!("pré-prompt: {args}").dark_grey());
                    }
                    continue;
                }
                "ps" => {
                    let l = crate::modelctl::ps(&rt.cfg).await;
                    if l.is_empty() {
                        println!("  nenhum modelo carregado");
                    }
                    for m in l {
                        println!(
                            "  {} {} ctx {} {} {}",
                            m.backend.clone().cyan(),
                            m.model,
                            m.context.unwrap_or(0),
                            m.size_mb.map(crate::sysmon::gb).unwrap_or_default(),
                            m.detail.dark_grey()
                        );
                    }
                    continue;
                }
                "load" => {
                    let mut it = args.split_whitespace();
                    let spec = it.next().unwrap_or("");
                    let mut ctx = None;
                    let mut off = crate::modelctl::Offload::default();
                    let mut bad = None;
                    for a in it {
                        let r = match a.split_once('=') {
                            Some(("gpu", v)) => crate::modelctl::parse_layers(v).map(|n| off.gpu_layers = Some(n)),
                            Some(("moe" | "cpu-moe" | "cpu_moe", v)) => crate::modelctl::parse_moe(v).map(|n| off.cpu_moe = Some(n)),
                            Some(("vision" | "visao" | "visão", v)) => crate::modelctl::parse_vision(v).map(|x| off.vision = Some(x)),
                            Some(("margem" | "margin", v)) => v.parse().map(|n| off.vram_margin_mb = Some(n)).map_err(|e| anyhow::anyhow!("{e}")),
                            Some(("ctx", _)) | None if v_is_num(a) => { ctx = a.trim_start_matches("ctx=").parse().ok(); Ok(()) }
                            _ => Err(anyhow::anyhow!("opção desconhecida: {a}")),
                        };
                        if let Err(e) = r { bad = Some(e); }
                    }
                    if let Some(e) = bad {
                        println!("{}", format!("{e}. Uso: /load <modelo> [ctx] [gpu=auto|all|cpu|N] [moe=all|N] [vision=on|off|auto] [margem=MB]").red());
                        continue;
                    }
                    match crate::modelctl::load_offload(&rt.cfg, spec, ctx, &off, None).await {
                        Ok(m) => {
                            println!("{}", m.green());
                            agent.set_model(spec);
                        }
                        Err(e) => println!("{}", e.to_string().red()),
                    }
                    continue;
                }
                "unload" => {
                    let spec = if args.is_empty() { "all" } else { args };
                    match crate::modelctl::unload(&rt.cfg, spec).await {
                        Ok(m) => println!("{m}"),
                        Err(e) => println!("{}", e.to_string().red()),
                    }
                    continue;
                }
                "search" | "buscar" => {
                    match crate::hub::search(args, 20).await {
                        Ok(v) => {
                            for m in v {
                                println!("  {}  {} ↓ {} ♥", m.id.cyan(), m.downloads, m.likes);
                            }
                        }
                        Err(e) => println!("{}", e.to_string().red()),
                    }
                    continue;
                }
                "download" | "baixar" => {
                    let mut it = args.split_whitespace();
                    let repo = it.next().unwrap_or("");
                    let quant = it.next();
                    if let Err(e) = crate::cli::download(&rt.cfg, repo, quant, false, "hf").await {
                        println!("{}", e.to_string().red());
                    }
                    continue;
                }
                "logs" => {
                    let _ = crate::logging::show(args.parse().unwrap_or(30), false, None).await;
                    continue;
                }
                "todos" => {
                    for t in agent.ctx.todos.lock().await.iter() {
                        println!("  [{}] {}", t.status, t.content);
                    }
                    continue;
                }
                "resume" => {
                    let list = session::list();
                    for (i, s) in list.iter().take(15).enumerate() {
                        println!(
                            "  {}. {} {}",
                            i + 1,
                            s.title,
                            s.updated.get(..16).unwrap_or("").to_string().dark_grey()
                        );
                    }
                    print!("número > ");
                    let _ = std::io::stdout().flush();
                    if let Some(s) = read_line()
                        .parse::<usize>()
                        .ok()
                        .and_then(|n| list.get(n.wrapping_sub(1)))
                    {
                        agent.messages = s.messages.clone();
                        sid = s.id.clone();
                        println!("{}", format!("retomada: {}", s.title).dark_grey());
                    }
                    continue;
                }
                _ => {
                    if let Some(c) = rt.resources.command(name) {
                        to_send = c.body.replace("$ARGUMENTS", args);
                        for (i, a) in args.split_whitespace().enumerate() {
                            to_send = to_send.replace(&format!("${}", i + 1), a);
                        }
                    } else if let Some(s) = rt.resources.skill(name) {
                        to_send = format!(
                            "Use a skill '{}' (chame a ferramenta skill primeiro). {}",
                            s.name, args
                        );
                    } else {
                        println!(
                            "{}",
                            format!("comando desconhecido: /{name} (veja /help)").red()
                        );
                        continue;
                    }
                }
            }
        }
        match run_turn(&mut agent, &mut rx, &mut p, &to_send).await {
            Ok(_) => {}
            Err(e) => println!("{}", format!("erro: {e:#}").red()),
        }
        let model_used = agent
            .endpoint
            .as_ref()
            .map(|e| format!("{}::{}", e.0.name, e.1))
            .unwrap_or_default();
        let _ = session::save(&sid, &rt.cwd, &model_used, &agent.messages);
        if rt.cfg.ui.show_stats {
            if let Some(l) = p.status_line() {
                println!("{}", l.dark_grey());
            }
        }
    }
    Ok(())
}

/// Modo não interativo: `iam run "prompt"`.
pub async fn headless(
    rt: Runtime,
    model: String,
    mode: String,
    prompt: String,
    quiet: bool,
) -> Result<()> {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let approver: Arc<dyn Approver> = if mode == "yolo" {
        Arc::new(crate::tools::AutoApprove)
    } else {
        Arc::new(CliApprover {
            lock: Mutex::new(()),
        })
    };
    let mut agent = rt.agent(tx, approver, &model, &mode);
    if quiet {
        let r = agent.run(&prompt).await;
        while rx.try_recv().is_ok() {}
        println!("{}", r?);
        return Ok(());
    }
    let mut p = Printer::new(rt.cfg.ui.show_reasoning);
    run_turn(&mut agent, &mut rx, &mut p, &prompt).await?;
    Ok(())
}

/// "32768" ou "ctx=32768"
fn v_is_num(a: &str) -> bool {
    a.trim_start_matches("ctx=").parse::<usize>().is_ok()
}

/// Separa argumentos respeitando aspas: add "meu arquivo.pdf" outro.docx
fn shell_words(s: &str) -> Vec<String> {
    let mut out = vec![];
    let mut cur = String::new();
    let mut q: Option<char> = None;
    for ch in s.chars() {
        match (q, ch) {
            (None, '"') | (None, '\'') => q = Some(ch),
            (Some(c), x) if x == c => q = None,
            (None, c) if c.is_whitespace() => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            (_, c) => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}
