//! Memória persistente entre conversas (estilo "memory" do Claude, mas em arquivo local e editável):
//! `~/.iam/memory.md` vale para todas as conversas e `<pasta>/.iam/memory.md` vale para o projeto.
//! O conteúdo é injetado no prompt de sistema e pode ser mantido pela ferramenta `memory`.

use anyhow::{bail, Result};
use std::path::{Path, PathBuf};

/// Quanto da memória entra no prompt de sistema (caracteres).
const MAX_PROMPT_CHARS: usize = 6000;
/// Tamanho máximo do arquivo (caracteres) para não comer o contexto do modelo.
const MAX_FILE_CHARS: usize = 12000;

pub fn global_path() -> PathBuf {
    crate::config::iam_home().join("memory.md")
}

pub fn project_path(cwd: &Path) -> PathBuf {
    cwd.join(".iam").join("memory.md")
}

fn path_for(scope: &str, cwd: &Path) -> PathBuf {
    let s = scope.trim().to_lowercase();
    if s.starts_with("proj") || s == "project" || s == "local" || s == "pasta" {
        project_path(cwd)
    } else {
        global_path()
    }
}

pub fn read_global() -> String {
    std::fs::read_to_string(global_path()).unwrap_or_default()
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

/// Memória global + memória do projeto, pronta para entrar no prompt (truncada se for enorme).
pub fn for_prompt(cwd: &Path) -> String {
    let g = read(&global_path());
    let p = read(&project_path(cwd));
    let mut out = String::new();
    if !g.trim().is_empty() {
        out.push_str("## Memória global (todas as conversas)\n");
        out.push_str(g.trim());
        out.push('\n');
    }
    if !p.trim().is_empty() {
        out.push_str("## Memória deste projeto\n");
        out.push_str(p.trim());
        out.push('\n');
    }
    if out.chars().count() > MAX_PROMPT_CHARS {
        let cut: String = out.chars().take(MAX_PROMPT_CHARS).collect();
        return format!("{cut}\n[... memória truncada: edite em ~/.iam/memory.md ou peça à ferramenta memory para limpar ...]\n");
    }
    out
}

fn write(path: &Path, text: &str) -> Result<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(path, text)?;
    Ok(())
}

fn scope_path(scope: &str, cwd: &Path) -> PathBuf {
    path_for(scope, cwd)
}

pub fn list(scope: &str, cwd: &Path) -> Result<String> {
    let p = scope_path(scope, cwd);
    let t = read(&p);
    Ok(if t.trim().is_empty() {
        format!("A memória está vazia ({}).", p.display())
    } else {
        format!("{} ({} caracteres):\n{}", p.display(), t.chars().count(), t.trim())
    })
}

pub fn add(scope: &str, cwd: &Path, text: &str) -> Result<String> {
    let text = text.trim();
    if text.is_empty() {
        bail!("informe text (o fato/preferência a guardar)");
    }
    let p = scope_path(scope, cwd);
    let cur = read(&p);
    let line = format!("- {}", text.replace('\n', "\n  "));
    let total = cur.chars().count() + line.chars().count();
    if total > MAX_FILE_CHARS {
        bail!(
            "a memória está cheia ({} de {} caracteres). Remova itens antigos com action=remove/replace ou edite em Ajustes › Memória.",
            cur.chars().count(),
            MAX_FILE_CHARS
        );
    }
    let mut out = cur.trim_end().to_string();
    if !out.is_empty() {
        out.push('\n');
    }
    out.push_str(&line);
    out.push('\n');
    write(&p, &out)?;
    Ok(format!("Memória salva em {}:\n{}", p.display(), out.trim()))
}

pub fn remove(scope: &str, cwd: &Path, text: &str) -> Result<String> {
    let text = text.trim();
    if text.is_empty() {
        bail!("informe text");
    }
    let p = scope_path(scope, cwd);
    let cur = read(&p);
    let needle = text.to_lowercase();
    let kept: Vec<&str> = cur.lines().filter(|l| !l.to_lowercase().contains(&needle)).collect();
    let removed = cur.lines().count().saturating_sub(kept.len());
    if removed == 0 {
        return Ok(format!("Nada encontrado na memória para remover ('{text}')."));
    }
    write(&p, &(kept.join("\n") + "\n"))?;
    Ok(format!("{removed} linha(s) removida(s) da memória."))
}

pub fn replace(scope: &str, cwd: &Path, old: &str, new: &str) -> Result<String> {
    let old = old.trim();
    if old.is_empty() {
        bail!("informe old_text");
    }
    let p = scope_path(scope, cwd);
    let cur = read(&p);
    let n = cur.matches(old).count();
    if n == 0 {
        return Ok(format!("Nada encontrado na memória para substituir ('{old}')."));
    }
    write(&p, &cur.replace(old, new))?;
    Ok(format!("{n} ocorrência(s) substituída(s) na memória."))
}

pub fn write_global(text: &str) -> Result<()> {
    write(&global_path(), text)
}
