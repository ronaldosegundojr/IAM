//! Subcomandos de gerenciamento: modelos, GGUF, link, skills, agentes, plugins, MCP, doctor.

use crate::color::Stylize;
use crate::config::{iam_home, Config, LinkPeer};
use crate::llm::Router;
use crate::resources::{set_plugin_enabled, Resources};
use anyhow::{anyhow, bail, Context, Result};
use clap::Subcommand;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

#[derive(Subcommand)]
pub enum GgufCmd {
    /// Lista os .gguf encontrados (pastas do LM Studio, models.gguf_dirs e blobs do Ollama)
    Scan,
    /// Mostra metadados de um GGUF
    Info { spec: String },
    /// Sobe um GGUF no llama-server e mantém rodando (API OpenAI em models.gguf_port)
    Serve { spec: String },
    /// Adiciona uma pasta de GGUFs ao config (--ollama para pasta de modelos do Ollama)
    AddDir {
        path: String,
        #[arg(long)]
        ollama: bool,
    },
}

#[derive(Subcommand)]
pub enum LinkCmd {
    /// Compartilha os modelos desta máquina com seus outros dispositivos
    Serve,
    /// Status do LM Link (LM Studio) e dos peers do IAM Link
    Status,
    /// Adiciona um dispositivo remoto
    Add {
        name: String,
        url: String,
        #[arg(long)]
        token: Option<String>,
    },
    /// Remove um dispositivo
    Remove { name: String },
    /// Define o dispositivo preferido quando um modelo existe em vários
    Prefer { device: String },
    /// Mostra (ou gera) o token desta máquina
    Token {
        #[arg(long)]
        regenerate: bool,
    },
    /// Repassa para `lms link ...` (LM Studio): enable, disable, status, set-device-name, set-preferred-device
    Lms {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
}

#[derive(Subcommand)]
pub enum ResCmd {
    List,
    Show {
        name: String,
    },
    /// Instala de um repositório git (URL ou dono/repo) ou pasta local
    Install {
        source: String,
        /// Instala no projeto atual (./.iam) em vez de global (~/.iam)
        #[arg(long)]
        project: bool,
    },
    Remove {
        name: String,
    },
}

#[derive(Subcommand)]
pub enum PluginCmd {
    List,
    /// Instala de um repositório git, marketplace do Claude (todos, ou só um com plugin@dono/repo) ou pasta local
    Install {
        source: String,
    },
    Enable {
        name: String,
    },
    Disable {
        name: String,
    },
    Remove {
        name: String,
    },
}

#[derive(Subcommand)]
pub enum McpCmd {
    List,
    /// Adiciona servidor stdio: iam mcp add nome -- npx -y pacote  | HTTP: iam mcp add nome --url https://...
    Add {
        name: String,
        #[arg(long)]
        url: Option<String>,
        /// Variáveis de ambiente KEY=VALOR
        #[arg(long)]
        env: Vec<String>,
        /// Cabeçalhos HTTP "Nome: valor"
        #[arg(long)]
        header: Vec<String>,
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        command: Vec<String>,
    },
    Remove {
        name: String,
    },
    Enable {
        name: String,
    },
    Disable {
        name: String,
    },
    /// Conecta e lista as ferramentas
    Test {
        name: String,
    },
}

// ---------------- modelos ----------------

pub async fn print_models(cfg: &Config, router: &Router) {
    for (name, r) in router.list_all().await {
        match r {
            Ok(ms) if !ms.is_empty() => {
                println!("{}", format!("■ {name}").bold());
                for m in ms.iter().take(60) {
                    let st = match m.loaded {
                        Some(true) => "carregado".green().to_string(),
                        Some(false) => "disponível".dark_grey().to_string(),
                        None => String::new(),
                    };
                    let ctx = m
                        .context
                        .map(|c| format!("ctx {}k", c / 1024))
                        .unwrap_or_default();
                    println!("  {}  {} {}", m.id, st, ctx.dark_grey());
                }
                if ms.len() > 60 {
                    println!("  … +{} modelos", ms.len() - 60);
                }
            }
            Ok(_) => println!("{}", format!("■ {name}: sem modelos").dark_grey()),
            Err(e) => println!(
                "{}",
                format!(
                    "□ {name}: offline ({})",
                    crate::types::truncate(&e.to_string(), 90)
                )
                .dark_grey()
            ),
        }
    }
    let g = crate::gguf::scan(cfg);
    if !g.is_empty() {
        println!(
            "{}",
            format!("■ GGUF locais ({}) — use -m gguf:<nome>", g.len()).bold()
        );
        for m in &g {
            println!(
                "  {}  {} {} {}{}",
                m.id,
                crate::gguf::human_size(m.size).dark_grey(),
                m.quant().dark_grey(),
                m.meta
                    .context_length
                    .map(|c| format!("ctx {}k ", c / 1024))
                    .unwrap_or_default()
                    .dark_grey(),
                if m.mmproj.is_some() {
                    "visão".magenta().to_string()
                } else {
                    String::new()
                }
            );
        }
    }
}

pub async fn gguf(mut cfg: Config, cmd: GgufCmd) -> Result<()> {
    match cmd {
        GgufCmd::Scan => {
            let all = crate::gguf::scan(&cfg);
            println!(
                "Pastas: {}",
                crate::gguf::default_gguf_dirs(&cfg)
                    .iter()
                    .chain(crate::gguf::default_ollama_dirs(&cfg).iter())
                    .map(|p| p.display().to_string())
                    .collect::<Vec<_>>()
                    .join(" | ")
            );
            for m in &all {
                println!(
                    "{}\n    {} · {} · {} · arq. {} · ctx {} · tools {}{}",
                    m.id.clone().cyan(),
                    crate::gguf::human_size(m.size),
                    m.quant(),
                    m.meta.size_label.clone().unwrap_or_default(),
                    m.meta.architecture.clone().unwrap_or_default(),
                    m.meta.context_length.unwrap_or(0),
                    if m.meta.template_supports_tools {
                        "sim"
                    } else {
                        "?"
                    },
                    if m.mmproj.is_some() {
                        " · visão (mmproj)"
                    } else {
                        ""
                    }
                );
            }
            println!("{} modelos", all.len());
        }
        GgufCmd::Info { spec } => {
            let m = crate::gguf::find(&cfg, &spec)?;
            println!("{}", serde_json::to_string_pretty(&m)?);
        }
        GgufCmd::Serve { spec } => {
            let mgr = crate::gguf::ServerManager::default();
            let (url, id) = mgr.ensure(&cfg, &spec).await?;
            println!("{id} carregado em {url} (API OpenAI). Ele continua residente; descarregue com `iam models unload`.");
        }
        GgufCmd::AddDir { path, ollama } => {
            if !Path::new(&path).exists() {
                bail!("pasta não existe: {path}");
            }
            let list = if ollama {
                &mut cfg.models.ollama_dirs
            } else {
                &mut cfg.models.gguf_dirs
            };
            if !list.contains(&path) {
                list.push(path.clone());
                cfg.save()?;
            }
            println!("adicionada: {path}");
        }
    }
    Ok(())
}

// ---------------- link ----------------

pub async fn link(mut cfg: Config, cmd: LinkCmd) -> Result<()> {
    match cmd {
        LinkCmd::Serve => crate::link::serve(&mut cfg).await?,
        LinkCmd::Status => crate::link::status(&cfg).await?,
        LinkCmd::Add { name, url, token } => {
            cfg.link.peers.retain(|p| p.name != name);
            cfg.link.peers.push(LinkPeer {
                name: name.clone(),
                url: url.clone(),
                token,
                enabled: true,
            });
            cfg.save()?;
            let r = Router::from_config(&cfg);
            match r
                .endpoints
                .iter()
                .find(|e| e.name == format!("link:{name}"))
                .unwrap()
                .list_models()
                .await
            {
                Ok(ms) => println!("{name} conectado: {} modelos", ms.len()),
                Err(e) => println!("{name} salvo, mas não respondeu agora: {e}"),
            }
        }
        LinkCmd::Remove { name } => {
            cfg.link.peers.retain(|p| p.name != name);
            cfg.save()?;
            println!("removido: {name}");
        }
        LinkCmd::Prefer { device } => {
            cfg.link.preferred_device = Some(device.clone());
            cfg.save()?;
            println!("dispositivo preferido: {device}");
        }
        LinkCmd::Token { regenerate } => {
            if regenerate || cfg.link.token.is_none() {
                cfg.link.token = Some(crate::link::new_token());
                cfg.save()?;
            }
            println!("{}", cfg.link.token.unwrap());
        }
        LinkCmd::Lms { args } => crate::link::lms_passthrough(&args).await?,
    }
    Ok(())
}

// ---------------- instalação de recursos ----------------

fn copy_dir(src: &Path, dst: &Path) -> Result<()> {
    std::fs::create_dir_all(dst)?;
    for e in std::fs::read_dir(src)? {
        let e = e?;
        let name = e.file_name();
        if name == ".git" {
            continue;
        }
        let to = dst.join(&name);
        if e.file_type()?.is_dir() {
            copy_dir(&e.path(), &to)?;
        } else {
            std::fs::copy(e.path(), to)?;
        }
    }
    Ok(())
}

/// Baixa (git clone) ou aponta para a pasta local de origem.
fn fetch_source(source: &str) -> Result<(PathBuf, Option<PathBuf>)> {
    let p = PathBuf::from(crate::tools::shellexpand_home(source));
    if p.exists() {
        return Ok((p, None));
    }
    let url = if source.starts_with("http") || source.starts_with("git@") {
        source.to_string()
    } else if regex::Regex::new(r"^[\w.-]+/[\w.-]+$")
        .unwrap()
        .is_match(source)
    {
        format!("https://github.com/{source}")
    } else {
        bail!("origem não encontrada: {source}");
    };
    let tmp = std::env::temp_dir().join(format!(
        "iam-install-{}",
        &uuid::Uuid::new_v4().simple().to_string()[..8]
    ));
    let st = std::process::Command::new("git")
        .args(["clone", "--depth", "1", &url])
        .arg(&tmp)
        .status()
        .context("git não encontrado")?;
    if !st.success() {
        bail!("git clone falhou para {url}");
    }
    Ok((tmp.clone(), Some(tmp)))
}

fn target_root(project: bool, cwd: &Path) -> PathBuf {
    if project {
        cwd.join(".iam")
    } else {
        iam_home()
    }
}

fn install_skills(src: &Path, dest_root: &Path) -> Result<Vec<String>> {
    let mut out = vec![];
    for e in ignore::WalkBuilder::new(src)
        .hidden(false)
        .max_depth(Some(5))
        .build()
        .flatten()
    {
        if e.file_name() == "SKILL.md" {
            let dir = e.path().parent().unwrap();
            let s = std::fs::read_to_string(e.path())?;
            let (fm, _) = crate::resources::split_frontmatter(&s);
            let name = fm
                .get("name")
                .and_then(|v| v.as_str())
                .map(String::from)
                .unwrap_or_else(|| dir.file_name().unwrap().to_string_lossy().to_string());
            let dst = dest_root.join("skills").join(&name);
            copy_dir(dir, &dst)?;
            out.push(name);
        }
    }
    Ok(out)
}

pub fn skills(cfg: &Config, cwd: &Path, cmd: ResCmd) -> Result<()> {
    let r = Resources::load(cfg, cwd);
    match cmd {
        ResCmd::List => {
            for s in &r.skills {
                println!(
                    "{}  {}\n    {}",
                    s.name.clone().cyan(),
                    s.origin.clone().dark_grey(),
                    crate::types::truncate(&s.description, 160)
                );
            }
        }
        ResCmd::Show { name } => {
            let s = r
                .skill(&name)
                .ok_or_else(|| anyhow!("skill não encontrada"))?;
            println!("{}\n\n{}", s.path.display(), s.body());
        }
        ResCmd::Install { source, project } => {
            let (src, tmp) = fetch_source(&source)?;
            let names = install_skills(&src, &target_root(project, cwd))?;
            if let Some(t) = tmp {
                let _ = std::fs::remove_dir_all(t);
            }
            if names.is_empty() {
                bail!("nenhum SKILL.md encontrado em {source}");
            }
            println!("skills instaladas: {}", names.join(", "));
        }
        ResCmd::Remove { name } => {
            let s = r
                .skill(&name)
                .ok_or_else(|| anyhow!("skill não encontrada"))?;
            std::fs::remove_dir_all(s.dir())?;
            println!("removida: {}", s.dir().display());
        }
    }
    Ok(())
}

pub fn agents(cfg: &Config, cwd: &Path, cmd: ResCmd) -> Result<()> {
    let r = Resources::load(cfg, cwd);
    match cmd {
        ResCmd::List => {
            for a in &r.agents {
                println!(
                    "{}  {}\n    {}\n    ferramentas: {}",
                    a.name.clone().cyan(),
                    a.origin.clone().dark_grey(),
                    crate::types::truncate(&a.description, 160),
                    a.tools
                        .as_ref()
                        .map(|t| t.join(", "))
                        .unwrap_or_else(|| "todas".into())
                );
            }
        }
        ResCmd::Show { name } => {
            let a = r
                .agent(&name)
                .ok_or_else(|| anyhow!("agente não encontrado"))?;
            println!("{}", a.prompt);
        }
        ResCmd::Install { source, project } => {
            let (src, tmp) = fetch_source(&source)?;
            let dst = target_root(project, cwd).join("agents");
            std::fs::create_dir_all(&dst)?;
            let mut n = 0;
            for e in ignore::WalkBuilder::new(&src)
                .hidden(false)
                .build()
                .flatten()
            {
                let p = e.path();
                let in_agents = p
                    .parent()
                    .map(|d| d.file_name().map(|f| f == "agents").unwrap_or(false))
                    .unwrap_or(false);
                if p.extension().map(|x| x == "md").unwrap_or(false) && (in_agents || src.is_file())
                {
                    std::fs::copy(p, dst.join(p.file_name().unwrap()))?;
                    n += 1;
                }
            }
            if let Some(t) = tmp {
                let _ = std::fs::remove_dir_all(t);
            }
            println!("{n} agente(s) instalado(s) em {}", dst.display());
        }
        ResCmd::Remove { name } => {
            let p = iam_home().join("agents").join(format!("{name}.md"));
            std::fs::remove_file(&p).with_context(|| format!("{} não existe", p.display()))?;
            println!("removido");
        }
    }
    Ok(())
}

pub fn plugins(cfg: &Config, cwd: &Path, cmd: PluginCmd) -> Result<()> {
    match cmd {
        PluginCmd::List => {
            let r = Resources::load(cfg, cwd);
            if r.plugins.is_empty() {
                println!("nenhum plugin. Instale com: iam plugins install <repo>");
            }
            for p in &r.plugins {
                println!(
                    "{} {} v{}  {}\n    {}",
                    if p.enabled {
                        "●".green()
                    } else {
                        "○".dark_grey()
                    },
                    p.name.clone().cyan(),
                    p.version,
                    p.path.display().to_string().dark_grey(),
                    p.description
                );
            }
        }
        PluginCmd::Install { source } => {
            // "plugin@dono/repo" instala só um plugin de um marketplace
            let (only, source) = match source.split_once('@') {
                Some((n, s)) if !s.is_empty() && !source.starts_with("git@") => {
                    (Some(n.to_string()), s.to_string())
                }
                _ => (None, source.clone()),
            };
            let (src, tmp) = fetch_source(&source)?;
            let dst_root = iam_home().join("plugins");
            std::fs::create_dir_all(&dst_root)?;
            let mut installed = vec![];
            let mut failed = vec![];
            let market = src.join(".claude-plugin").join("marketplace.json");
            if market.exists() {
                let v: Value = serde_json::from_str(&std::fs::read_to_string(&market)?)?;
                let mut clones: std::collections::HashMap<String, PathBuf> = Default::default();
                let mut temps = vec![];
                for p in v["plugins"].as_array().cloned().unwrap_or_default() {
                    let name = p["name"].as_str().unwrap_or("plugin").to_string();
                    if only.as_ref().is_some_and(|o| o != &name) {
                        continue;
                    }
                    // formatos de "source" do marketplace do Claude Code
                    let s = &p["source"];
                    let resolved: Result<PathBuf> = (|| {
                        if let Some(rel) = s.as_str() {
                            return Ok(src.join(rel.trim_start_matches("./")));
                        }
                        let url = match s["source"].as_str().unwrap_or("") {
                            "github" => format!("https://github.com/{}", s["repo"].as_str().unwrap_or("")),
                            _ => s["url"].as_str().unwrap_or("").to_string(),
                        };
                        if url.is_empty() {
                            bail!("origem desconhecida: {s}");
                        }
                        let root = match clones.get(&url) {
                            Some(r) => r.clone(),
                            None => {
                                let (r, t) = fetch_source(&url)?;
                                if let Some(t) = t {
                                    temps.push(t);
                                }
                                clones.insert(url.clone(), r.clone());
                                r
                            }
                        };
                        Ok(match s["path"].as_str() {
                            Some(sub) => root.join(sub.trim_start_matches("./")),
                            None => root,
                        })
                    })();
                    match resolved {
                        Ok(dir) if dir.exists() => {
                            copy_dir(&dir, &dst_root.join(&name))?;
                            installed.push(name);
                        }
                        Ok(dir) => failed.push(format!("{name} (pasta {} não existe)", dir.display())),
                        Err(e) => failed.push(format!("{name} ({e})")),
                    }
                }
                for t in temps {
                    let _ = std::fs::remove_dir_all(t);
                }
                if let Some(o) = &only {
                    if installed.is_empty() && failed.is_empty() {
                        bail!("o marketplace não tem o plugin '{o}'");
                    }
                }
            } else {
                let pj = [
                    src.join(".claude-plugin/plugin.json"),
                    src.join(".iam-plugin/plugin.json"),
                    src.join("plugin.json"),
                ]
                .into_iter()
                .find(|p| p.exists());
                let name = match &pj {
                    Some(p) => serde_json::from_str::<Value>(&std::fs::read_to_string(p)?)?["name"]
                        .as_str()
                        .map(String::from),
                    None => None,
                }
                .unwrap_or_else(|| {
                    src.file_name()
                        .unwrap()
                        .to_string_lossy()
                        .trim_start_matches("iam-install-")
                        .to_string()
                });
                let dst = dst_root.join(&name);
                copy_dir(&src, &dst)?;
                if pj.is_none() {
                    // sem manifesto: cria um para o IAM reconhecer como plugin
                    std::fs::create_dir_all(dst.join(".iam-plugin"))?;
                    std::fs::write(
                        dst.join(".iam-plugin/plugin.json"),
                        serde_json::to_string_pretty(
                            &json!({"name": name, "version": "0.0.0", "description": format!("instalado de {source}")}),
                        )?,
                    )?;
                }
                installed.push(name);
            }
            if let Some(t) = tmp {
                let _ = std::fs::remove_dir_all(t);
            }
            println!("plugins instalados: {}", installed.join(", "));
            if !failed.is_empty() {
                println!("{}", format!("não instalados: {}", failed.join("; ")).yellow());
            }
        }
        PluginCmd::Enable { name } => {
            set_plugin_enabled(&name, true)?;
            println!("ativado: {name}");
        }
        PluginCmd::Disable { name } => {
            set_plugin_enabled(&name, false)?;
            println!("desativado: {name}");
        }
        PluginCmd::Remove { name } => {
            let r = Resources::load(cfg, cwd);
            let p = r
                .plugins
                .iter()
                .find(|p| p.name == name)
                .ok_or_else(|| anyhow!("plugin não encontrado"))?;
            if !p.path.starts_with(iam_home()) {
                bail!(
                    "{} não foi instalado pelo IAM; remova manualmente",
                    p.path.display()
                );
            }
            std::fs::remove_dir_all(&p.path)?;
            println!("removido: {name}");
        }
    }
    Ok(())
}

// ---------------- MCP ----------------

fn mcp_file() -> PathBuf {
    iam_home().join("mcp.json")
}

fn read_mcp() -> Value {
    std::fs::read_to_string(mcp_file())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(json!({"mcpServers": {}}))
}

fn write_mcp(v: &Value) -> Result<()> {
    std::fs::create_dir_all(iam_home())?;
    std::fs::write(mcp_file(), serde_json::to_string_pretty(v)?)?;
    Ok(())
}

pub async fn mcp(cfg: &Config, cwd: &Path, cmd: McpCmd) -> Result<()> {
    match cmd {
        McpCmd::List => {
            let r = Resources::load(cfg, cwd);
            for (n, c) in &r.mcp {
                let what = c.url.clone().unwrap_or_else(|| {
                    format!(
                        "{} {}",
                        c.command.clone().unwrap_or_default(),
                        c.args.join(" ")
                    )
                });
                println!(
                    "{} {}  {}",
                    if c.disabled {
                        "○".dark_grey()
                    } else {
                        "●".green()
                    },
                    n.clone().cyan(),
                    what.dark_grey()
                );
            }
            println!(
                "{}",
                format!(
                    "config: {}  (ative com `iam mcp enable <nome>`)",
                    mcp_file().display()
                )
                .dark_grey()
            );
        }
        McpCmd::Add {
            name,
            url,
            env,
            header,
            command,
        } => {
            let mut v = read_mcp();
            let mut s = json!({});
            if let Some(u) = url {
                s["type"] = json!("http");
                s["url"] = json!(u);
                let h: serde_json::Map<String, Value> = header
                    .iter()
                    .filter_map(|x| x.split_once(':'))
                    .map(|(k, v)| (k.trim().to_string(), json!(v.trim())))
                    .collect();
                if !h.is_empty() {
                    s["headers"] = Value::Object(h);
                }
            } else {
                let (c, a) = command.split_first().ok_or_else(|| anyhow!("informe o comando após --  (ex.: iam mcp add fs -- npx -y @modelcontextprotocol/server-filesystem C:\\)"))?;
                s["command"] = json!(c);
                s["args"] = json!(a);
            }
            let e: serde_json::Map<String, Value> = env
                .iter()
                .filter_map(|x| x.split_once('='))
                .map(|(k, v)| (k.to_string(), json!(v)))
                .collect();
            if !e.is_empty() {
                s["env"] = Value::Object(e);
            }
            v["mcpServers"][&name] = s;
            write_mcp(&v)?;
            println!("adicionado: {name}");
        }
        McpCmd::Remove { name } => {
            let mut v = read_mcp();
            v["mcpServers"].as_object_mut().map(|m| m.remove(&name));
            write_mcp(&v)?;
            println!("removido: {name}");
        }
        McpCmd::Enable { name } => toggle_mcp(&name, false)?,
        McpCmd::Disable { name } => toggle_mcp(&name, true)?,
        McpCmd::Test { name } => {
            let r = Resources::load(cfg, cwd);
            let mut c = r
                .mcp
                .get(&name)
                .cloned()
                .ok_or_else(|| anyhow!("servidor não encontrado"))?;
            c.disabled = false;
            let cl = crate::mcp::McpClient::connect(&name, &c).await?;
            println!(
                "{} conectado — {} ferramentas:",
                name.green(),
                cl.tools.len()
            );
            for t in &cl.tools {
                println!(
                    "  {} {}",
                    t["name"].as_str().unwrap_or("").cyan(),
                    crate::types::truncate(t["description"].as_str().unwrap_or(""), 100)
                        .dark_grey()
                );
            }
        }
    }
    Ok(())
}

pub(crate) fn toggle_mcp_quiet(name: &str, disabled: bool) -> Result<()> {
    let mut v = read_mcp();
    if v["mcpServers"].get(name).is_none() {
        return Ok(());
    }
    v["mcpServers"][name]["disabled"] = json!(disabled);
    write_mcp(&v)
}

pub(crate) fn toggle_mcp(name: &str, disabled: bool) -> Result<()> {
    let mut v = read_mcp();
    if v["mcpServers"].get(name).is_none() {
        bail!("'{name}' não está em {}", mcp_file().display());
    }
    v["mcpServers"][name]["disabled"] = json!(disabled);
    write_mcp(&v)?;
    println!("{} {name}", if disabled { "desativado" } else { "ativado" });
    Ok(())
}

// ---------------- doctor ----------------

pub async fn doctor(cfg: &Config) -> Result<()> {
    println!("{}", "Provedores".bold());
    let r = Router::from_config(cfg);
    for (name, res) in r.list_all().await {
        match res {
            Ok(m) => println!("  {} {name}: {} modelos", "✓".green(), m.len()),
            Err(e) => println!(
                "  {} {name}: {}",
                "✗".red(),
                crate::types::truncate(&e.to_string(), 100)
            ),
        }
    }
    let skipped: Vec<&String> = cfg
        .providers
        .keys()
        .filter(|k| !r.endpoints.iter().any(|e| &e.name == *k))
        .collect();
    if !skipped.is_empty() {
        println!(
            "  {}",
            format!(
                "sem chave/desativados: {}",
                skipped
                    .iter()
                    .map(|s| s.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
            .dark_grey()
        );
    }
    println!("{}", "Ferramentas".bold());
    let ls = crate::gguf::find_llama_server(cfg);
    println!(
        "  {} llama-server {}",
        if ls.is_some() {
            "✓".green()
        } else {
            "✗".yellow()
        },
        ls.map(|p| p.display().to_string()).unwrap_or_else(|| {
            "(necessário só para rodar gguf: direto; coloque em ~/.iam/bin)".into()
        })
    );
    for b in ["git", "gh", "lms", "ollama", "node", "npx", "uvx", "docker"] {
        let ok = which::which(b).is_ok();
        println!("  {} {b}", if ok { "✓".green() } else { "·".dark_grey() });
    }
    let g = crate::gguf::scan(cfg);
    println!(
        "{}\n  {} modelos GGUF encontrados",
        "Modelos locais".bold(),
        g.len()
    );
    println!("{}\n  {}", "Config".bold(), Config::path().display());
    Ok(())
}

// ---------------- modelos: memória, download, presets, papéis ----------------

#[derive(Subcommand)]
pub enum ModelsCmd {
    /// Lista modelos de todos os provedores e GGUFs locais (padrão)
    List,
    /// Modelos carregados na memória (LM Studio, Ollama, llama-server)
    Ps,
    /// Carrega na memória: lmstudio::chave | ollama::nome | gguf:nome
    Load {
        spec: String,
        #[arg(long)]
        ctx: Option<usize>,
        /// Camadas na GPU: auto, 0 (só RAM/CPU), N, all (todas). Fica gravado no preset do modelo
        #[arg(long)]
        gpu: Option<String>,
        /// MoE: camadas com experts na RAM (N), all (todos) ou 0 (nenhum)
        #[arg(long = "cpu-moe")]
        cpu_moe: Option<String>,
        /// No modo auto: VRAM a deixar livre (MB)
        #[arg(long = "vram-margin")]
        vram_margin: Option<u32>,
        /// Visão própria do modelo (mmproj): on, off ou auto
        #[arg(long)]
        vision: Option<String>,
    },
    /// Descarrega um modelo (ou "all")
    Unload {
        #[arg(default_value = "all")]
        spec: String,
    },
    /// Busca GGUF no Hugging Face
    Search { query: Vec<String> },
    /// Lista os arquivos GGUF de um repositório do Hugging Face
    Files { repo: String },
    /// Baixa um modelo. --via hf (padrão, salva GGUF na sua pasta) | ollama | lmstudio
    Download {
        repo: String,
        /// Quantização (ex.: Q4_K_M, Q5_K_M, Q8_0)
        #[arg(long, short)]
        quant: Option<String>,
        #[arg(long, default_value = "hf")]
        via: String,
        /// Baixa também o mmproj (visão)
        #[arg(long)]
        mmproj: bool,
    },
    /// Mostra ou edita o preset de um modelo: iam models preset "*qwen3*" temperature=0.6 context_length=32768 draft_model=gguf:qwen3-0.6b
    Preset {
        pattern: Option<String>,
        settings: Vec<String>,
    },
    /// Define o modelo de um papel: iam models role vision gguf:gemma-4-12B   (papéis: main, vision, fast, subagent)
    Role {
        role: Option<String>,
        spec: Option<String>,
    },
    /// Estima a memória para rodar um GGUF com um contexto
    Estimate {
        spec: String,
        #[arg(long)]
        ctx: Option<usize>,
    },
}

pub async fn download(
    cfg: &Config,
    repo: &str,
    quant: Option<&str>,
    mmproj: bool,
    via: &str,
) -> Result<()> {
    use std::io::Write;
    let progress = |d: u64, t: u64, s: f64| {
        print!("\r  {}", crate::hub::bar(d, t, s));
        let _ = std::io::stdout().flush();
    };
    match via {
        "ollama" => crate::hub::ollama_pull(cfg, repo, &progress).await?,
        "lmstudio" => crate::hub::lmstudio_download(cfg, repo, quant, &progress).await?,
        _ => {
            let files = crate::hub::files(repo).await?;
            let pick = crate::hub::pick(&files, quant, mmproj)?;
            for f in &pick {
                println!("{} ({})", f.path, crate::gguf::human_size(f.size));
                let p = crate::hub::download_file(cfg, repo, &f.path, &progress).await?;
                println!("\n  → {}", p.display());
            }
        }
    }
    println!("\nconcluído");
    Ok(())
}

pub async fn models(mut cfg: Config, cmd: Option<ModelsCmd>) -> Result<()> {
    match cmd.unwrap_or(ModelsCmd::List) {
        ModelsCmd::List => print_models(&cfg, &Router::from_config(&cfg)).await,
        ModelsCmd::Ps => {
            let l = crate::modelctl::ps(&cfg).await;
            if l.is_empty() {
                println!("nenhum modelo carregado");
            }
            for m in l {
                println!(
                    "{} {}\n    ctx {} · {}{} · {}",
                    m.backend.clone().cyan(),
                    m.model,
                    m.context.unwrap_or(0),
                    m.size_mb
                        .map(crate::sysmon::gb)
                        .unwrap_or_else(|| "?".into()),
                    m.vram_mb
                        .map(|v| format!(" ({} na VRAM)", crate::sysmon::gb(v)))
                        .unwrap_or_default(),
                    m.detail.dark_grey()
                );
            }
            println!();
            crate::sysmon::print().await;
        }
        ModelsCmd::Load {
            spec,
            ctx,
            gpu,
            cpu_moe,
            vram_margin,
            vision,
        } => {
            let off = crate::modelctl::Offload {
                gpu_layers: gpu.as_deref().map(crate::modelctl::parse_layers).transpose()?,
                cpu_moe: cpu_moe.as_deref().map(crate::modelctl::parse_moe).transpose()?,
                vram_margin_mb: vram_margin,
                vision: vision.as_deref().map(crate::modelctl::parse_vision).transpose()?,
            };
            println!(
                "{}",
                crate::modelctl::load_offload(&cfg, &spec, ctx, &off, None).await?
            )
        }
        ModelsCmd::Unload { spec } => println!("{}", crate::modelctl::unload(&cfg, &spec).await?),
        ModelsCmd::Search { query } => {
            for m in crate::hub::search(&query.join(" "), 25).await? {
                println!(
                    "{}  {}",
                    m.id.cyan(),
                    format!("↓{} ♥{} {}", m.downloads, m.likes, m.updated).dark_grey()
                );
            }
        }
        ModelsCmd::Files { repo } => {
            for f in crate::hub::files(&repo).await? {
                println!(
                    "{}  {}",
                    f.path,
                    crate::gguf::human_size(f.size).dark_grey()
                );
            }
        }
        ModelsCmd::Download {
            repo,
            quant,
            via,
            mmproj,
        } => download(&cfg, &repo, quant.as_deref(), mmproj, &via).await?,
        ModelsCmd::Preset { pattern, settings } => {
            let Some(pat) = pattern else {
                for p in &cfg.model_presets {
                    println!("{}", toml::to_string(p)?.trim());
                    println!("---");
                }
                return Ok(());
            };
            let idx = cfg
                .model_presets
                .iter()
                .position(|p| p.pattern == pat)
                .unwrap_or_else(|| {
                    cfg.model_presets.insert(
                        0,
                        crate::config::ModelPreset {
                            pattern: pat.clone(),
                            ..Default::default()
                        },
                    );
                    0
                });
            if !settings.is_empty() {
                let mut t = toml::Value::try_from(&cfg.model_presets[idx])?;
                for kv in &settings {
                    let (k, v) = kv
                        .split_once('=')
                        .ok_or_else(|| anyhow!("use chave=valor"))?;
                    let val: toml::Value = toml::from_str(&format!("x = {v}"))
                        .map(|t: toml::Table| t["x"].clone())
                        .unwrap_or(toml::Value::String(v.into()));
                    if v.is_empty() || v == "none" {
                        t.as_table_mut().unwrap().remove(k);
                    } else {
                        t.as_table_mut().unwrap().insert(k.into(), val);
                    }
                }
                cfg.model_presets[idx] = t.try_into()?;
                cfg.save()?;
            }
            println!("{}", toml::to_string(&cfg.model_presets[idx])?);
        }
        ModelsCmd::Role { role, spec } => match (role.as_deref(), spec) {
            (None, _) => {
                println!(
                    "main      {}",
                    if cfg.default_model.is_empty() {
                        "(automático)"
                    } else {
                        &cfg.default_model
                    }
                );
                println!(
                    "vision    {}",
                    cfg.roles
                        .vision
                        .as_deref()
                        .unwrap_or("(o próprio modelo principal)")
                );
                println!(
                    "fast      {}",
                    cfg.roles
                        .fast
                        .as_deref()
                        .unwrap_or("(o próprio modelo principal)")
                );
                println!(
                    "subagent  {}",
                    cfg.roles
                        .subagent
                        .as_deref()
                        .unwrap_or("(o mesmo do principal)")
                );
                println!(
                    "descrição automática de imagens: {}",
                    cfg.roles.auto_describe_images
                );
                return Ok(());
            }
            (Some(r), Some(s)) => {
                let v = if s == "none" { None } else { Some(s.clone()) };
                match r {
                    "main" => cfg.default_model = v.unwrap_or_default(),
                    "vision" => cfg.roles.vision = v,
                    "fast" => cfg.roles.fast = v,
                    "subagent" => cfg.roles.subagent = v,
                    _ => bail!("papel desconhecido: {r} (main, vision, fast, subagent)"),
                }
                cfg.save()?;
                println!("{r} = {s}");
            }
            (Some(_), None) => bail!("informe o modelo (ou none)"),
        },
        ModelsCmd::Estimate { spec, ctx } => {
            let m = crate::gguf::find(&cfg, &spec)?;
            let ctx = ctx.unwrap_or_else(|| cfg.ctx_for(&m.id));
            let (w, kv) = crate::sysmon::estimate_gguf_mb(&m, ctx);
            let s = crate::sysmon::snapshot().await;
            println!(
                "{}\n  pesos {} + KV/overhead {} (ctx {}) = {}",
                m.id,
                crate::sysmon::gb(w),
                crate::sysmon::gb(kv),
                ctx,
                crate::sysmon::gb(w + kv).bold()
            );
            println!(
                "  disponível: VRAM livre {} + RAM livre {}",
                crate::sysmon::gb(s.vram_free_mb()),
                crate::sysmon::gb(s.ram_available_mb)
            );
            let verdict = if w + kv <= s.vram_free_mb() {
                "cabe inteiro na GPU".green().to_string()
            } else if w + kv <= s.vram_free_mb() + s.ram_available_mb {
                "roda dividido entre GPU e RAM (mais lento)"
                    .yellow()
                    .to_string()
            } else {
                "não deve caber: reduza o contexto ou use uma quantização menor"
                    .red()
                    .to_string()
            };
            println!("  {verdict}");
            let p = cfg.preset_for(&m.id);
            let ngl = p.gpu_layers.unwrap_or(cfg.models.gpu_layers);
            if ngl >= 0 || p.cpu_moe.is_some() {
                let (g, r) = crate::sysmon::estimate_split_mb(&m, ctx, ngl, p.cpu_moe.unwrap_or(0));
                println!(
                    "  divisão escolhida (gpu={ngl}, cpu-moe={}): ~{} na GPU + ~{} na RAM",
                    p.cpu_moe.unwrap_or(0),
                    crate::sysmon::gb(g),
                    crate::sysmon::gb(r)
                );
            } else {
                println!("  divisão: automática (o llama-server decide pela VRAM livre). Para escolher: iam models load {} --gpu N --cpu-moe N", spec);
            }
        }
    }
    Ok(())
}

#[derive(Subcommand)]
pub enum PromptCmd {
    List,
    Show {
        name: String,
    },
    /// Define o pré-prompt padrão
    Use {
        name: String,
    },
    /// Cria um pré-prompt novo em ~/.iam/prompts
    New {
        name: String,
        text: Vec<String>,
    },
}

pub fn prompts(mut cfg: Config, cwd: &Path, cmd: Option<PromptCmd>) -> Result<()> {
    match cmd.unwrap_or(PromptCmd::List) {
        PromptCmd::List => {
            for (n, d, p) in crate::prompts::list(cwd) {
                println!(
                    "{}{}  {}\n    {}",
                    n.clone().cyan(),
                    if n == cfg.system_prompt {
                        " (padrão)"
                    } else {
                        ""
                    },
                    d,
                    p.display().to_string().dark_grey()
                );
            }
        }
        PromptCmd::Show { name } => println!("{}", crate::prompts::resolve(cwd, &name)),
        PromptCmd::Use { name } => {
            cfg.system_prompt = name.clone();
            cfg.save()?;
            println!("pré-prompt padrão: {name}");
        }
        PromptCmd::New { name, text } => {
            let p = iam_home().join("prompts").join(format!("{name}.md"));
            std::fs::create_dir_all(p.parent().unwrap())?;
            std::fs::write(
                &p,
                format!("---\ndescription: {name}\n---\n{}\n", text.join(" ")),
            )?;
            println!("criado: {} (edite à vontade)", p.display());
        }
    }
    Ok(())
}

// ---------------- notebooks (RAG)

#[derive(clap::Subcommand)]
pub enum NbCmd {
    /// Lista os notebooks
    List,
    /// Cria um notebook
    Create { name: String },
    /// Adiciona arquivos (PDF, DOCX, PPTX, planilhas, HTML, texto, código, imagens)
    Add {
        notebook: String,
        files: Vec<PathBuf>,
    },
    /// Mostra as fontes de um notebook
    Show { notebook: String },
    /// Remove uma fonte
    Remove { notebook: String, source: String },
    /// Busca trechos (teste da recuperação)
    Search { notebook: String, query: Vec<String> },
    /// Calcula os embeddings que faltam (precisa de roles.embedding)
    Embed { notebook: String },
    /// Apaga o notebook
    Delete { notebook: String },
}

pub async fn nb(rt: &crate::session::Runtime, cmd: Option<NbCmd>) -> Result<()> {
    use crate::notebook as nb;
    match cmd.unwrap_or(NbCmd::List) {
        NbCmd::List => {
            let all = nb::list();
            if all.is_empty() {
                println!("nenhum notebook. Crie com: iam nb create \"Meu notebook\" e iam nb add \"Meu notebook\" arquivo.pdf");
            }
            for m in all {
                let chunks: usize = m.sources.iter().map(|s| s.chunks).sum();
                println!("{}  {} fontes · {} trechos  ({})", m.name.clone().bold(), m.sources.len(), chunks, m.id.dark_grey());
            }
            println!("{}", "conversar com um notebook: iam -n \"nome\"  (ou /notebook nome no chat)".dark_grey());
        }
        NbCmd::Create { name } => println!("criado: {}", nb::create(&name)?.name),
        NbCmd::Add { notebook, files } => {
            let m = nb::create(&notebook)?;
            let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
            let a = rt.agent(tx, std::sync::Arc::new(crate::tools::AutoApprove), "", "yolo");
            for f in expand_files(&files) {
                print!("{} … ", f.display());
                use std::io::Write;
                let _ = std::io::stdout().flush();
                match nb::add_file(&m.id, &f, None, Some(&a.ctx)).await {
                    Ok(s) => println!(
                        "{} trechos{}{}",
                        s.chunks,
                        if s.pages > 0 { format!(", {} páginas", s.pages) } else { String::new() },
                        s.note.map(|n| format!(" ({n})").yellow().to_string()).unwrap_or_default()
                    ),
                    Err(e) => println!("{}", format!("erro: {e:#}").red()),
                }
            }
            if rt.cfg.roles.embedding.is_some() {
                println!("calculando embeddings…");
                match nb::embed_pending(&rt.cfg, &rt.router, &m.id, |d, t| {
                    print!("\r  {d}/{t}");
                    use std::io::Write;
                    let _ = std::io::stdout().flush();
                })
                .await
                {
                    Ok(n) => println!("\r  {n} trechos com embeddings"),
                    // sem embeddings a busca continua funcionando por palavras-chave
                    Err(e) => println!("\r  {}", format!("embeddings não calculados ({e:#}); a busca usa palavras-chave").yellow()),
                }
            }
        }
        NbCmd::Show { notebook } => {
            let m = nb::find(&notebook)?;
            println!("{} ({})", m.name.bold(), m.id.dark_grey());
            for s in &m.sources {
                println!(
                    "  {} {}  {} · {}{} trechos{}{}",
                    if s.enabled { "●".green() } else { "○".dark_grey() },
                    s.name,
                    s.kind,
                    if s.pages > 0 { format!("{} p. · ", s.pages) } else { String::new() },
                    s.chunks,
                    if s.dim > 0 { " · embeddings".to_string() } else { String::new() },
                    s.note.as_ref().map(|n| format!(" ({n})").yellow().to_string()).unwrap_or_default()
                );
            }
        }
        NbCmd::Remove { notebook, source } => {
            nb::remove_source(&notebook, &source)?;
            println!("removida");
        }
        NbCmd::Search { notebook, query } => {
            let m = nb::find(&notebook)?;
            for (i, h) in nb::search(&rt.cfg, Some(&rt.router), &[m.id], &query.join(" "), 6).await?.iter().enumerate() {
                println!("{} {}\n{}\n", format!("[{}]", i + 1).bold(), h.label().cyan(), crate::types::truncate(&h.text, 600));
            }
        }
        NbCmd::Embed { notebook } => {
            let m = nb::find(&notebook)?;
            let n = nb::embed_pending(&rt.cfg, &rt.router, &m.id, |d, t| {
                print!("\r{d}/{t}");
                use std::io::Write;
                let _ = std::io::stdout().flush();
            })
            .await?;
            println!("\n{n} trechos");
        }
        NbCmd::Delete { notebook } => println!("apagado: {}", nb::delete(&notebook)?),
    }
    Ok(())
}

/// Pastas viram a lista dos arquivos suportados dentro delas.
fn expand_files(files: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = vec![];
    for f in files {
        if f.is_dir() {
            for e in ignore::WalkBuilder::new(f).build().flatten() {
                let p = e.path();
                let ext = p.extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
                if p.is_file() && crate::notebook::SUPPORTED.contains(&ext.as_str()) {
                    out.push(p.to_path_buf());
                }
            }
        } else {
            out.push(f.clone());
        }
    }
    out
}
