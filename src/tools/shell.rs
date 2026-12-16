//! Terminal: PowerShell no Windows, bash/sh no Linux.

use super::{arg_str, Category, Tool, ToolCtx};
use crate::types::{truncate, ToolSpec};
use anyhow::Result;
use async_trait::async_trait;
use serde_json::{json, Value};
use std::process::Stdio;
use std::time::Duration;

pub struct Bash;

pub fn shell_command(cmd: &str) -> tokio::process::Command {
    if cfg!(windows) {
        let exe = if which::which("pwsh").is_ok() {
            "pwsh"
        } else {
            "powershell"
        };
        let mut c = tokio::process::Command::new(exe);
        // Tudo em UTF-8: saída do console, pipes para programas externos e TODOS os cmdlets de
        // arquivo. Sem isso o Windows PowerShell 5.1 lê arquivos UTF-8 sem BOM como ANSI
        // (Get-Content) e regrava os acentos codificados duas vezes ("RelatÃ³rio").
        c.args(["-NoProfile", "-NonInteractive", "-Command", &format!("{PS_UTF8}{cmd}")]);
        utf8_env(&mut c);
        c
    } else {
        let exe = if which::which("bash").is_ok() {
            "bash"
        } else {
            "sh"
        };
        let mut c = tokio::process::Command::new(exe);
        c.args(["-c", cmd]);
        utf8_env(&mut c);
        c
    }
}

/// Prefixo do PowerShell que deixa leitura e escrita de arquivos em UTF-8.
pub const PS_UTF8: &str = "$ErrorActionPreference='Continue'; \
[Console]::OutputEncoding=[Text.UTF8Encoding]::new($false); [Console]::InputEncoding=[Text.UTF8Encoding]::new($false); \
$OutputEncoding=[Text.UTF8Encoding]::new($false); \
$PSDefaultParameterValues['*:Encoding']='utf8'; ";

/// Programas filhos (Python, Node) também em UTF-8.
fn utf8_env(c: &mut tokio::process::Command) {
    c.env("PYTHONUTF8", "1").env("PYTHONIOENCODING", "utf-8");
    if std::env::var("LANG").map(|l| l.is_empty()).unwrap_or(true) && !cfg!(windows) {
        c.env("LANG", "C.UTF-8");
    }
}

/// Sinais de texto UTF-8 lido como Latin-1/cp1252 ("Ã§", "Ã£", "â€”").
pub fn looks_mojibake(s: &str) -> bool {
    const PATS: [&str; 12] = ["Ã§", "Ã£", "Ã©", "Ã³", "Ãª", "Ã¡", "Ãµ", "Ã\u{AD}", "â€", "Ã‡", "Ã‰", "Ã´"];
    PATS.iter().filter(|p| s.contains(*p)).count() >= 1 && s.matches('Ã').count() + s.matches("â€").count() >= 2
}

#[async_trait]
impl Tool for Bash {
    fn spec(&self) -> ToolSpec {
        let sh = if cfg!(windows) { "PowerShell" } else { "bash" };
        ToolSpec {
            name: "bash".into(),
            description: format!(
                "Executa um comando no terminal ({sh}) no diretório de trabalho e devolve stdout+stderr. \
                 Use para git, gh, compiladores, gerenciadores de pacotes, testes e scripts. \
                 Para servidores/processos longos use background=true.{}",
                if cfg!(windows) {
                    " Para criar ou juntar arquivos de texto/código use write_file (append=true para partes), não Get-Content/Set-Content/Out-File/echo >."
                } else {
                    ""
                }
            ),
            parameters: json!({"type":"object","properties":{
                "command":{"type":"string"},
                "timeout_secs":{"type":"integer","description":"Padrão 120, máximo 1800"},
                "cwd":{"type":"string","description":"Pasta onde rodar (padrão: diretório de trabalho)"},
                "background":{"type":"boolean","description":"Roda em segundo plano e devolve o caminho do log"}
            },"required":["command"]}),
        }
    }
    fn category(&self) -> Category {
        Category::Exec
    }
    fn subject(&self, a: &Value) -> String {
        a["command"].as_str().unwrap_or("").into()
    }
    async fn run(&self, a: Value, ctx: &ToolCtx) -> Result<String> {
        let cmd = arg_str(&a, "command")?;
        let dir = a["cwd"]
            .as_str()
            .map(|d| ctx.resolve(d))
            .unwrap_or_else(|| ctx.cwd.clone());
        let mut c = shell_command(cmd);
        c.current_dir(&dir)
            .stdin(Stdio::null())
            .env("IAM", "1")
            .env("GIT_TERMINAL_PROMPT", "0");
        #[cfg(windows)]
        {
            c.creation_flags(0x08000000);
        }
        if a["background"].as_bool().unwrap_or(false) {
            let logdir = crate::config::iam_home().join("logs");
            std::fs::create_dir_all(&logdir)?;
            let log = logdir.join(format!(
                "bg-{}.log",
                &uuid::Uuid::new_v4().simple().to_string()[..8]
            ));
            let f = std::fs::File::create(&log)?;
            c.stdout(Stdio::from(f.try_clone()?)).stderr(Stdio::from(f));
            let child = c.spawn()?;
            return Ok(format!(
                "Iniciado em segundo plano (pid {:?}). Log: {}",
                child.id(),
                log.display()
            ));
        }
        c.stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let t = a["timeout_secs"].as_u64().unwrap_or(120).min(1800);
        let child = c.spawn()?;
        match tokio::time::timeout(Duration::from_secs(t), child.wait_with_output()).await {
            Ok(Ok(o)) => {
                let mut s = String::from_utf8_lossy(&o.stdout).to_string();
                let e = String::from_utf8_lossy(&o.stderr);
                if !e.trim().is_empty() {
                    s.push_str("\n[stderr]\n");
                    s.push_str(&e);
                }
                let code = o.status.code().unwrap_or(-1);
                let warn = if looks_mojibake(&s) {
                    "\n[aviso do IAM: a saída tem acentos corrompidos (ex.: \"Ã§\", \"â€\"). Algum arquivo foi lido ou gravado na codificação errada. \
                     Não junte arquivos com Get-Content/Set-Content/Out-File: use write_file com append=true, ou em Python open(..., encoding='utf-8'). \
                     Confira e regenere os arquivos afetados.]"
                } else {
                    ""
                };
                Ok(format!("{}\n[código de saída: {code}]{warn}", truncate(s.trim(), 30000)))
            }
            Ok(Err(e)) => Err(e.into()),
            Err(_) => Ok(format!("[tempo esgotado após {t}s; o processo foi encerrado. Use background=true para processos longos]")),
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn mojibake() {
        assert!(super::looks_mojibake("RelatÃ³rio de VisÃ£o â€” teste"));
        assert!(!super::looks_mojibake("Relatório de Visão — teste"));
        assert!(!super::looks_mojibake("Ãrvore"));
    }
}
