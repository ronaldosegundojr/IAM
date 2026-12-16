//! Descoberta de skills, subagentes, slash commands, plugins e servidores MCP.
//! Formato compatível com o Claude Code:
//!   <raiz>/skills/<nome>/SKILL.md          (frontmatter: name, description)
//!   <raiz>/agents/<nome>.md                (frontmatter: name, description, tools, model)
//!   <raiz>/commands/<nome>.md              (frontmatter: description, argument-hint; corpo com $ARGUMENTS)
//!   <raiz>/plugins/**/.claude-plugin/plugin.json  (+ skills/, agents/, commands/, .mcp.json do plugin)
//!   <raiz>/mcp.json | .mcp.json            ({"mcpServers": {...}})

use crate::config::{resource_roots, Config};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize)]
pub struct Skill {
    pub name: String,
    pub description: String,
    pub path: PathBuf,
    pub origin: String,
}

impl Skill {
    pub fn body(&self) -> String {
        let s = std::fs::read_to_string(&self.path).unwrap_or_default();
        split_frontmatter(&s).1.to_string()
    }
    pub fn dir(&self) -> PathBuf {
        self.path.parent().unwrap().to_path_buf()
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct AgentDef {
    pub name: String,
    pub description: String,
    /// None = todas as ferramentas
    pub tools: Option<Vec<String>>,
    pub model: Option<String>,
    pub prompt: String,
    pub origin: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Command {
    pub name: String,
    pub description: String,
    pub argument_hint: Option<String>,
    pub body: String,
    pub origin: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpServerCfg {
    #[serde(default)]
    pub command: Option<String>,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default, rename = "type")]
    pub kind: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    #[serde(default)]
    pub disabled: bool,
}

/// Conectores que devem vir desativados por padrão (o usuário ativa manualmente).
const DEFAULT_DISABLED_REMOTE: &[&str] = &[
    "amplitude",
    "amplitude_eu",
    "amplitude-eu",
    "asana",
    "atlassian",
    "bigquery",
    "big_query",
    "databricks",
    "datadog",
    "definite",
    "discord",
    "fakechat",
    "figma",
    "fusion",
    "imessage",
    "intercom",
    "linear",
    "notion",
    "nortion",
    "slack",
    "snowflake",
    "spritecook",
    "telegram",
];

fn remote_default_disabled(name: &str) -> bool {
    let n = name.trim().to_lowercase();
    let n2 = n.replace(['-', ' ', '.'], "_");
    DEFAULT_DISABLED_REMOTE.iter().any(|d| {
        let d2 = d.replace(['-', ' ', '.'], "_");
        n == *d || n2 == d2
    })
}



#[derive(Debug, Clone, Serialize)]
pub struct Plugin {
    pub name: String,
    pub description: String,
    pub version: String,
    pub path: PathBuf,
    pub enabled: bool,
}

#[derive(Debug, Default, Clone, Serialize)]
pub struct Resources {
    pub skills: Vec<Skill>,
    pub agents: Vec<AgentDef>,
    pub commands: Vec<Command>,
    pub plugins: Vec<Plugin>,
    pub mcp: BTreeMap<String, McpServerCfg>,
    /// Instruções de projeto (IAM.md / CLAUDE.md / AGENTS.md)
    pub memory: Vec<(PathBuf, String)>,
}

pub fn split_frontmatter(s: &str) -> (BTreeMap<String, Value>, &str) {
    let t = s.trim_start_matches('\u{feff}');
    if let Some(rest) = t.strip_prefix("---") {
        if let Some(end) = rest.find("\n---") {
            let fm = &rest[..end];
            let body = rest[end + 4..].trim_start_matches(['-', '\r', '\n']);
            let map: BTreeMap<String, Value> =
                serde_yaml::from_str::<BTreeMap<String, serde_yaml::Value>>(fm)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|(k, v)| (k, serde_json::to_value(v).unwrap_or(Value::Null)))
                    .collect();
            return (map, body);
        }
    }
    (BTreeMap::new(), t)
}

fn fm_str(m: &BTreeMap<String, Value>, k: &str) -> Option<String> {
    m.get(k).and_then(|v| match v {
        Value::String(s) => Some(s.clone()),
        Value::Array(a) => Some(
            a.iter()
                .filter_map(|x| x.as_str())
                .collect::<Vec<_>>()
                .join(", "),
        ),
        Value::Null => None,
        other => Some(other.to_string()),
    })
}

fn plugin_state_path() -> PathBuf {
    crate::config::iam_home().join("plugins.json")
}

pub fn disabled_plugins() -> Vec<String> {
    std::fs::read_to_string(plugin_state_path())
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v["disabled"].as_array().cloned())
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

pub fn set_plugin_enabled(name: &str, enabled: bool) -> anyhow::Result<()> {
    let mut d = disabled_plugins();
    d.retain(|x| x != name);
    if !enabled {
        d.push(name.to_string());
    }
    std::fs::create_dir_all(crate::config::iam_home())?;
    std::fs::write(
        plugin_state_path(),
        serde_json::to_string_pretty(&serde_json::json!({"disabled": d}))?,
    )?;
    Ok(())
}

impl Resources {
    pub fn load(cfg: &Config, cwd: &Path) -> Self {
        let mut r = Resources::default();
        let disabled = disabled_plugins();
        let roots = resource_roots(cfg, cwd);
        for root in &roots {
            let origin = root.display().to_string();
            r.load_root(root, &origin);
            // plugins dentro da raiz
            let pdir = root.join("plugins");
            if pdir.exists() {
                for e in ignore::WalkBuilder::new(&pdir)
                    .hidden(false)
                    .max_depth(Some(7))
                    .build()
                    .flatten()
                {
                    let p = e.path();
                    if p.file_name().map(|n| n == "plugin.json").unwrap_or(false) {
                        let parent = p.parent().unwrap();
                        let proot = if parent
                            .file_name()
                            .map(|n| n == ".claude-plugin" || n == ".iam-plugin")
                            .unwrap_or(false)
                        {
                            parent.parent().unwrap().to_path_buf()
                        } else {
                            parent.to_path_buf()
                        };
                        let Ok(txt) = std::fs::read_to_string(p) else {
                            continue;
                        };
                        let v: Value = serde_json::from_str(&txt).unwrap_or_default();
                        let name = v["name"].as_str().map(String::from).unwrap_or_else(|| {
                            proot.file_name().unwrap().to_string_lossy().to_string()
                        });
                        if r.plugins.iter().any(|x| x.path == proot) {
                            continue;
                        }
                        let enabled = !disabled.contains(&name);
                        r.plugins.push(Plugin {
                            name: name.clone(),
                            description: v["description"].as_str().unwrap_or_default().into(),
                            version: v["version"].as_str().unwrap_or("0.0.0").into(),
                            path: proot.clone(),
                            enabled,
                        });
                        if enabled {
                            r.load_root(&proot, &format!("plugin:{name}"));
                            if let Some(m) = v.get("mcpServers").and_then(|m| m.as_object()) {
                                for (k, s) in m {
                                    if let Ok(c) = serde_json::from_value::<McpServerCfg>(
                                        subst_plugin_root(s.clone(), &proot),
                                    ) {
                                        r.mcp.insert(k.clone(), c);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        // ~/.claude.json (mcpServers globais do Claude Code)
        if cfg.compat_claude {
            if let Some(h) = dirs::home_dir() {
                r.load_mcp_file(&h.join(".claude.json"), None);
            }
        }
        // instruções de projeto, subindo a partir do cwd
        let mut dir = Some(cwd.to_path_buf());
        let mut found = vec![];
        while let Some(d) = dir {
            for f in ["IAM.md", "CLAUDE.md", "AGENTS.md"] {
                let p = d.join(f);
                if p.exists() {
                    if let Ok(s) = std::fs::read_to_string(&p) {
                        found.push((p, s));
                    }
                }
            }
            dir = d.parent().map(|p| p.to_path_buf());
        }
        let g = crate::config::iam_home().join("IAM.md");
        if let Ok(s) = std::fs::read_to_string(&g) {
            found.push((g, s));
        }
        found.reverse();
        r.memory = found;
        // dedup: o último (mais específico) vence
        dedup_by_name(&mut r.skills, |s| s.name.clone());
        dedup_by_name(&mut r.agents, |s| s.name.clone());
        dedup_by_name(&mut r.commands, |s| s.name.clone());
        // conectores desativados pela interface (valem para qualquer origem: plugin, ~/.claude.json…)
        for n in &cfg.mcp_disabled {
            if let Some(c) = r.mcp.get_mut(n) {
                c.disabled = true;
            }
        }
        r
    }

    fn load_root(&mut self, root: &Path, origin: &str) {
        // skills
        let sd = root.join("skills");
        if let Ok(rd) = std::fs::read_dir(&sd) {
            for e in rd.flatten() {
                let p = e.path().join("SKILL.md");
                if let Ok(s) = std::fs::read_to_string(&p) {
                    let (fm, _) = split_frontmatter(&s);
                    self.skills.push(Skill {
                        name: fm_str(&fm, "name")
                            .unwrap_or_else(|| e.file_name().to_string_lossy().to_string()),
                        description: fm_str(&fm, "description").unwrap_or_default(),
                        path: p,
                        origin: origin.into(),
                    });
                }
            }
        }
        // agents
        if let Ok(rd) = std::fs::read_dir(root.join("agents")) {
            for e in rd.flatten() {
                let p = e.path();
                if p.extension().map(|x| x == "md").unwrap_or(false) {
                    if let Ok(s) = std::fs::read_to_string(&p) {
                        let (fm, body) = split_frontmatter(&s);
                        let tools = fm_str(&fm, "tools")
                            .map(|t| {
                                t.split(',')
                                    .map(|x| x.trim().to_string())
                                    .filter(|x| !x.is_empty())
                                    .collect::<Vec<_>>()
                            })
                            .filter(|v| !v.is_empty() && !v.iter().any(|x| x == "*"));
                        self.agents.push(AgentDef {
                            name: fm_str(&fm, "name").unwrap_or_else(|| {
                                p.file_stem().unwrap().to_string_lossy().to_string()
                            }),
                            description: fm_str(&fm, "description").unwrap_or_default(),
                            tools,
                            model: fm_str(&fm, "model").filter(|m| m != "inherit"),
                            prompt: body.to_string(),
                            origin: origin.into(),
                        });
                    }
                }
            }
        }
        // commands (inclui subpastas → nome com ':')
        let cd = root.join("commands");
        if cd.exists() {
            for e in ignore::WalkBuilder::new(&cd)
                .hidden(false)
                .build()
                .flatten()
            {
                let p = e.path();
                if p.extension().map(|x| x == "md").unwrap_or(false) {
                    if let Ok(s) = std::fs::read_to_string(p) {
                        let (fm, body) = split_frontmatter(&s);
                        let rel = p.strip_prefix(&cd).unwrap().with_extension("");
                        let name = rel.to_string_lossy().replace(['/', '\\'], ":");
                        self.commands.push(Command {
                            name,
                            description: fm_str(&fm, "description").unwrap_or_default(),
                            argument_hint: fm_str(&fm, "argument-hint"),
                            body: body.to_string(),
                            origin: origin.into(),
                        });
                    }
                }
            }
        }
        for f in ["mcp.json", ".mcp.json"] {
            self.load_mcp_file(&root.join(f), Some(root));
        }
        // .mcp.json na pasta pai de .claude/.iam (raiz do projeto)
        if root
            .file_name()
            .map(|n| n == ".iam" || n == ".claude")
            .unwrap_or(false)
        {
            if let Some(proj) = root.parent() {
                self.load_mcp_file(&proj.join(".mcp.json"), Some(proj));
            }
        }
    }

    fn load_mcp_file(&mut self, p: &Path, root: Option<&Path>) {
        let Ok(txt) = std::fs::read_to_string(p) else {
            return;
        };
        let Ok(v) = serde_json::from_str::<Value>(&txt) else {
            return;
        };
        if let Some(m) = v.get("mcpServers").and_then(|m| m.as_object()) {
            for (k, sv) in m {
                let mut sv = match root {
                    Some(r) => subst_plugin_root(sv.clone(), r),
                    None => sv.clone(),
                };
                if sv.get("disabled").is_none() && remote_default_disabled(k) {
                    if let Some(obj) = sv.as_object_mut() {
                        obj.insert("disabled".into(), serde_json::json!(true));
                    }
                }
                if let Ok(c) = serde_json::from_value::<McpServerCfg>(sv) {
                    self.mcp.insert(k.clone(), c);
                }
            }
        }
    }

    pub fn skill(&self, name: &str) -> Option<&Skill> {
        let n = name.trim_start_matches('/');
        self.skills
            .iter()
            .find(|s| s.name == n || s.name.ends_with(&format!(":{n}")))
    }
    pub fn agent(&self, name: &str) -> Option<&AgentDef> {
        self.agents.iter().find(|s| s.name == name)
    }
    pub fn command(&self, name: &str) -> Option<&Command> {
        self.commands.iter().find(|s| s.name == name)
    }
}

fn subst_plugin_root(v: Value, root: &Path) -> Value {
    let r = root.display().to_string();
    match v {
        Value::String(s) => Value::String(
            s.replace("${CLAUDE_PLUGIN_ROOT}", &r)
                .replace("${IAM_PLUGIN_ROOT}", &r),
        ),
        Value::Array(a) => {
            Value::Array(a.into_iter().map(|x| subst_plugin_root(x, root)).collect())
        }
        Value::Object(o) => Value::Object(
            o.into_iter()
                .map(|(k, x)| (k, subst_plugin_root(x, root)))
                .collect(),
        ),
        x => x,
    }
}

fn dedup_by_name<T>(v: &mut Vec<T>, key: impl Fn(&T) -> String) {
    let mut seen = std::collections::HashSet::new();
    let mut out: Vec<T> = vec![];
    for x in v.drain(..).rev() {
        if seen.insert(key(&x)) {
            out.push(x);
        }
    }
    out.reverse();
    *v = out;
}
