//! IAM — harness local para agentes de IA.

mod agent;
mod anthropic;
mod assets;
mod cli;
mod color;
mod config;
mod deps;
mod connectors;
mod diagram;
mod docs;
mod gguf;
mod hub;
mod link;
mod llm;
mod logging;
mod mcp;
mod memory;
mod modelctl;
mod notebook;
mod ocr;
mod permissions;
mod preview;
mod prompts;
mod repl;
mod resources;
mod server;
mod session;
mod sysmon;
mod tests;
mod tools;
mod types;

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(
    name = "iam",
    version,
    about = "Harness local de agentes de IA: LLMs locais (LM Studio, Ollama, llama.cpp, GGUF) e pagos, skills, subagentes, plugins, MCP e Link entre dispositivos"
)]
struct Cli {
    /// Modelo: "provedor::modelo", "modelo@dispositivo", "gguf:nome" ou só "modelo"
    #[arg(short, long, global = true, default_value = "")]
    model: String,
    /// Modo de permissão: ask | auto-edit | yolo | plan
    #[arg(long, global = true)]
    mode: Option<String>,
    /// Diretório de trabalho
    #[arg(short = 'C', long, global = true)]
    dir: Option<std::path::PathBuf>,
    /// Não conectar aos servidores MCP
    #[arg(long, global = true)]
    no_mcp: bool,
    /// Pré-prompt (nome em ~/.iam/prompts ou texto)
    #[arg(short = 'p', long, global = true)]
    prompt: Option<String>,
    /// Anexa notebooks (RAG) à conversa: -n contratos -n manuais
    #[arg(short = 'n', long = "notebook", global = true)]
    notebooks: Vec<String>,
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Chat interativo no terminal (padrão)
    Chat {
        /// Retoma a última sessão (ou a de id informado)
        #[arg(long, num_args = 0..=1, default_missing_value = "")]
        resume: Option<String>,
    },
    /// Executa um prompt sem interação e sai
    Run {
        prompt: Vec<String>,
        /// Imprime só a resposta final
        #[arg(short, long)]
        quiet: bool,
    },
    /// Interface web (chat estilo LM Studio) em http://127.0.0.1:7421
    Serve {
        #[arg(long, default_value = "127.0.0.1:7421")]
        addr: String,
        /// Também compartilha os modelos desta máquina pelo IAM Link
        #[arg(long)]
        link: bool,
        /// Abre o navegador
        #[arg(long)]
        open: bool,
    },
    /// Modelos: listar, carregados (ps), carregar/descarregar, buscar/baixar, presets, papéis (visão etc.)
    Models {
        #[command(subcommand)]
        cmd: Option<cli::ModelsCmd>,
    },
    /// RAM, VRAM, CPU e memória usada
    System,
    /// Logs (requisições, tokens/s, ferramentas, carregamentos, erros)
    Logs {
        #[arg(short, default_value_t = 40)]
        n: usize,
        #[arg(short, long)]
        follow: bool,
        /// Filtra por tipo: request, tool, load, unload, download, vision, error
        #[arg(long)]
        kind: Option<String>,
    },
    /// Pré-prompts (prompts de sistema)
    Prompts {
        #[command(subcommand)]
        cmd: Option<cli::PromptCmd>,
    },
    /// Conectores (servidores MCP remotos como os do Claude, com login OAuth)
    Connectors {
        #[command(subcommand)]
        cmd: Option<crate::connectors::ConnCmd>,
    },
    /// Modelos GGUF locais (llama.cpp)
    Gguf {
        #[command(subcommand)]
        cmd: cli::GgufCmd,
    },
    /// LM Link (LM Studio) e IAM Link (entre suas máquinas)
    Link {
        #[command(subcommand)]
        cmd: cli::LinkCmd,
    },
    /// Skills (formato SKILL.md do Claude)
    Skills {
        #[command(subcommand)]
        cmd: cli::ResCmd,
    },
    /// Subagentes (agents/*.md)
    Agents {
        #[command(subcommand)]
        cmd: cli::ResCmd,
    },
    /// Plugins (pacotes com skills, agentes, comandos e MCP)
    Plugins {
        #[command(subcommand)]
        cmd: cli::PluginCmd,
    },
    /// Conectores MCP
    Mcp {
        #[command(subcommand)]
        cmd: cli::McpCmd,
    },
    /// Notebooks (RAG estilo NotebookLM): fontes que o modelo consulta para responder
    #[command(alias = "notebook")]
    Nb {
        #[command(subcommand)]
        cmd: Option<cli::NbCmd>,
    },
    /// OCR de PDFs escaneados: `iam ocr` mostra o que está disponível, `iam ocr install` baixa o PDFium
    Ocr {
        #[arg(default_value = "status")]
        action: String,
    },
    /// Cria ~/.iam com configuração, skills, agentes, comandos e conectores padrão
    Init {
        /// Sobrescreve os arquivos padrão
        #[arg(long)]
        force: bool,
    },
    /// Executa uma ferramenta diretamente: iam tool create_xlsx '{"path":"a.xlsx",...}'
    Tool { name: String, args: String },
    /// Verifica provedores, llama-server, navegador, git, gh e lms
    Doctor,
    /// Mostra o caminho e o conteúdo da configuração
    Config,
}

#[tokio::main]
async fn main() {
    // `iam ... | head` não deve entrar em pânico quando o pipe fecha
    #[cfg(unix)]
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }
    #[cfg(windows)]
    {
        let _ = crossterm::ansi_support::supports_ansi();
    }
    if let Err(e) = real_main().await {
        eprintln!("erro: {e:#}");
        std::process::exit(1);
    }
}

async fn real_main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    color::init();
    let cwd = match &cli.dir {
        Some(d) => std::fs::canonicalize(d)?,
        None => std::env::current_dir()?,
    };
    if !config::Config::path().exists() {
        assets::install_defaults(false)?;
    }
    if let Some(p) = &cli.prompt {
        std::env::set_var("IAM_SYSTEM_PROMPT", p);
    }
    if !cli.notebooks.is_empty() {
        let ids: Vec<String> = cli
            .notebooks
            .iter()
            .map(|n| notebook::find(n).map(|m| m.id))
            .collect::<anyhow::Result<_>>()?;
        std::env::set_var("IAM_NOTEBOOKS", ids.join(","));
    }
    let cfg = config::Config::load(&cwd)?;
    logging::init(&cfg);
    let mode = cli
        .mode
        .clone()
        .unwrap_or_else(|| cfg.permission_mode.clone());
    let model = if cli.model.is_empty() {
        cfg.default_model.clone()
    } else {
        cli.model.clone()
    };
    match cli.cmd.unwrap_or(Cmd::Chat { resume: None }) {
        Cmd::Chat { resume } => {
            let rt = session::Runtime::init(&cwd, !cli.no_mcp).await?;
            repl::chat(rt, model, mode, resume).await
        }
        Cmd::Run { prompt, quiet } => {
            let rt = session::Runtime::init(&cwd, !cli.no_mcp).await?;
            repl::headless(rt, model, mode, prompt.join(" "), quiet).await
        }
        Cmd::Serve { addr, link, open } => {
            // a interface abre na hora; os conectores MCP conectam em segundo plano
            let rt = session::Runtime::init(&cwd, false).await?;
            server::serve(rt, &addr, link, open, model, mode, !cli.no_mcp).await
        }
        Cmd::Models { cmd } => cli::models(cfg, cmd).await,
        Cmd::System => {
            sysmon::print().await;
            Ok(())
        }
        Cmd::Logs { n, follow, kind } => logging::show(n, follow, kind).await,
        Cmd::Prompts { cmd } => cli::prompts(cfg, &cwd, cmd),
        Cmd::Connectors { cmd } => connectors::run(&cfg, cmd).await,
        Cmd::Gguf { cmd } => cli::gguf(cfg, cmd).await,
        Cmd::Link { cmd } => cli::link(cfg, cmd).await,
        Cmd::Skills { cmd } => cli::skills(&cfg, &cwd, cmd),
        Cmd::Agents { cmd } => cli::agents(&cfg, &cwd, cmd),
        Cmd::Plugins { cmd } => cli::plugins(&cfg, &cwd, cmd),
        Cmd::Mcp { cmd } => cli::mcp(&cfg, &cwd, cmd).await,
        Cmd::Init { force } => {
            assets::install_defaults(force)?;
            println!("Pronto: {}", config::iam_home().display());
            Ok(())
        }
        Cmd::Doctor => cli::doctor(&cfg).await,
        Cmd::Ocr { action } => {
            if action == "install" {
                println!("{}", ocr::install().await?);
                println!("Para o Tesseract (mais rápido que o modelo de visão): {}",
                    if cfg!(windows) { "winget install UB-Mannheim.TesseractOCR (marque Portuguese em Additional language data)" }
                    else { "sudo apt install tesseract-ocr tesseract-ocr-por" });
            } else {
                println!("{}", ocr::status(&cfg));
            }
            Ok(())
        }
        Cmd::Nb { cmd } => {
            let rt = session::Runtime::init(&cwd, false).await?;
            cli::nb(&rt, cmd).await
        }
        Cmd::Tool { name, args } => {
            let rt = session::Runtime::init(&cwd, !cli.no_mcp).await?;
            let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
            let a = rt.agent(tx, std::sync::Arc::new(tools::AutoApprove), &model, "yolo");
            let v: serde_json::Value = serde_json::from_str(&args)?;
            let out = if name.starts_with("mcp__") {
                rt.mcp.call(&name, v).await?.0
            } else {
                let t = a
                    .tools
                    .iter()
                    .find(|t| t.spec().name == name)
                    .ok_or_else(|| anyhow::anyhow!("ferramenta {name} não existe"))?;
                t.run(v, &a.ctx).await?
            };
            println!("{out}");
            Ok(())
        }
        Cmd::Config => {
            println!(
                "# {}\n{}",
                config::Config::path().display(),
                toml::to_string_pretty(&cfg)?
            );
            Ok(())
        }
    }
}
