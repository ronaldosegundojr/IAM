//! Pré-prompts (prompts de sistema) configuráveis: ~/.iam/prompts/*.md e ./.iam/prompts/*.md

use crate::config::iam_home;
use std::path::{Path, PathBuf};

pub fn dirs(cwd: &Path) -> Vec<PathBuf> {
    vec![iam_home().join("prompts"), cwd.join(".iam").join("prompts")]
}

/// Lista (nome, descrição, caminho).
pub fn list(cwd: &Path) -> Vec<(String, String, PathBuf)> {
    let mut out: Vec<(String, String, PathBuf)> = vec![];
    for d in dirs(cwd) {
        if let Ok(rd) = std::fs::read_dir(&d) {
            for e in rd.flatten() {
                let p = e.path();
                if p.extension().map(|x| x == "md").unwrap_or(false) {
                    let name = p.file_stem().unwrap().to_string_lossy().to_string();
                    let s = std::fs::read_to_string(&p).unwrap_or_default();
                    let (fm, _) = crate::resources::split_frontmatter(&s);
                    let desc = fm
                        .get("description")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    out.retain(|x| x.0 != name);
                    out.push((name, desc, p));
                }
            }
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

const FALLBACK: &str = "Você é o IAM, um agente de IA que roda localmente no computador do usuário e usa ferramentas para pesquisar, programar e automatizar tarefas. Seja direto, verifique o que faz e confirme antes de ações destrutivas.";

/// Nome de um pré-prompt salvo → texto; qualquer outro texto é usado literalmente.
pub fn resolve(cwd: &Path, name_or_text: &str) -> String {
    let n = name_or_text.trim();
    if n.is_empty() {
        return FALLBACK.into();
    }
    if let Some((_, _, p)) = list(cwd).into_iter().rev().find(|x| x.0 == n) {
        let s = std::fs::read_to_string(p).unwrap_or_default();
        return crate::resources::split_frontmatter(&s).1.trim().to_string();
    }
    if !n.contains(' ') {
        return FALLBACK.into();
    }
    n.to_string()
}
