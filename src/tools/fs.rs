//! Ferramentas de arquivos: ler, escrever, editar, listar, glob, grep e busca no sistema.

use super::{arg_str, rel, Category, Tool, ToolCtx};
use crate::types::{truncate, ToolSpec};
use anyhow::{bail, Context, Result};
use async_trait::async_trait;
use serde_json::{json, Value};
use std::time::{Duration, Instant};

pub struct ReadFile;
pub struct WriteFile;
pub struct EditFile;
pub struct ListDir;
pub struct GlobTool;
pub struct Grep;
pub struct FindFiles;
pub struct MakeDir;

#[async_trait]
impl Tool for ReadFile {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "read_file".into(),
            description: "Lê um arquivo de texto e devolve as linhas numeradas. Use offset/limit para arquivos grandes.".into(),
            parameters: json!({"type":"object","properties":{
                "path":{"type":"string","description":"Caminho absoluto ou relativo ao diretório de trabalho"},
                "offset":{"type":"integer","description":"Linha inicial (1 = primeira)"},
                "limit":{"type":"integer","description":"Máximo de linhas (padrão 2000)"}
            },"required":["path"]}),
        }
    }
    fn category(&self) -> Category {
        Category::Read
    }
    fn subject(&self, a: &Value) -> String {
        a["path"].as_str().unwrap_or("").into()
    }
    async fn run(&self, a: Value, ctx: &ToolCtx) -> Result<String> {
        let p = ctx.resolve(arg_str(&a, "path")?);
        let ext = p
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        if ["xlsx", "xlsm", "xls", "ods"].contains(&ext.as_str()) {
            let lim = a["limit"].as_u64().unwrap_or(300) as usize;
            let p2 = p.clone();
            return tokio::task::spawn_blocking(move || crate::docs::read_spreadsheet(&p2, lim))
                .await?;
        }
        if ["pdf", "docx", "pptx", "rtf", "ipynb", "html", "htm"].contains(&ext.as_str()) {
            // documentos: texto extraído, por página quando houver
            let p2 = p.clone();
            let ex = tokio::task::spawn_blocking(move || crate::notebook::extract(&p2)).await??;
            let mut out = String::new();
            for (page, title, text) in &ex.parts {
                if let Some(n) = page {
                    out.push_str(&format!("\n--- página {n} ---\n"));
                } else if let Some(t) = title {
                    out.push_str(&format!("\n--- {t} ---\n"));
                }
                out.push_str(text);
            }
            if let Some(n) = ex.note {
                out.push_str(&format!("\n[{n}]"));
            }
            let off = a["offset"].as_u64().unwrap_or(1).max(1) as usize;
            let lim = a["limit"].as_u64().unwrap_or(2000) as usize;
            let total = out.lines().count();
            let body: Vec<&str> = out.lines().skip(off - 1).take(lim).collect();
            return Ok(format!(
                "{}{}",
                body.join("\n"),
                if off - 1 + lim < total {
                    format!("\n[… {} linhas no total; continue com offset={}. Para documentos grandes, um notebook (notebook_add) evita gastar contexto]", total, off + lim)
                } else {
                    String::new()
                }
            ));
        }
        if crate::tools::vision::IMAGE_EXT.contains(&ext.as_str()) {
            return Ok(format!(
                "{} é uma imagem. Use a ferramenta vision para analisá-la.",
                p.display()
            ));
        }
        let bytes = tokio::fs::read(&p)
            .await
            .with_context(|| format!("não foi possível ler {}", p.display()))?;
        if bytes.iter().take(8000).any(|b| *b == 0) {
            return Ok(format!("{} é binário ({} bytes)", p.display(), bytes.len()));
        }
        let s = String::from_utf8_lossy(&bytes);
        let off = a["offset"].as_u64().unwrap_or(1).max(1) as usize;
        let lim = a["limit"].as_u64().unwrap_or(2000) as usize;
        let total = s.lines().count();
        let mut out = String::new();
        for (i, l) in s.lines().enumerate().skip(off - 1).take(lim) {
            out.push_str(&format!(
                "{:>6}\t{}\n",
                i + 1,
                if l.len() > 2000 {
                    &l[..l.char_indices().nth(2000).map(|x| x.0).unwrap_or(l.len())]
                } else {
                    l
                }
            ));
        }
        if off - 1 + lim < total {
            out.push_str(&format!(
                "… ({} linhas no total; use offset para continuar)\n",
                total
            ));
        }
        if out.is_empty() {
            out = "(arquivo vazio)".into();
        }
        Ok(out)
    }
}

#[async_trait]
impl Tool for WriteFile {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "write_file".into(),
            description: "Cria ou sobrescreve um arquivo com o conteúdo informado. Cria as pastas que faltarem. \
                Arquivos grandes (mais de ~150 linhas): escreva em partes, a primeira normal e as seguintes com append=true.".into(),
            parameters: json!({"type":"object","properties":{
                "path":{"type":"string"},"content":{"type":"string"},
                "append":{"type":"boolean","description":"true = acrescenta ao fim do arquivo em vez de sobrescrever"}
            },"required":["path","content"]}),
        }
    }
    fn category(&self) -> Category {
        Category::Write
    }
    fn subject(&self, a: &Value) -> String {
        a["path"].as_str().unwrap_or("").into()
    }
    async fn run(&self, a: Value, ctx: &ToolCtx) -> Result<String> {
        let p = ctx.resolve(arg_str(&a, "path")?);
        let content = arg_str(&a, "content")?;
        if let Some(d) = p.parent() {
            tokio::fs::create_dir_all(d).await?;
        }
        let existed = p.exists();
        let (content_owned, enc_note) = encode_for_ext(&p, content, a["append"].as_bool() == Some(true) && existed);
        let content: &str = &content_owned;
        if a["append"].as_bool() == Some(true) && existed {
            use tokio::io::AsyncWriteExt;
            let mut f = tokio::fs::OpenOptions::new().append(true).open(&p).await?;
            f.write_all(content.as_bytes()).await?;
            let total = tokio::fs::read_to_string(&p).await.map(|s| s.lines().count()).unwrap_or(0);
            return Ok(format!("Acrescentado a {} (+{} linhas, {total} no total)", p.display(), content.lines().count()));
        }
        tokio::fs::write(&p, content).await?;
        if crate::tools::shell::looks_mojibake(content) {
            return Ok(format!(
                "{} {} ({} linhas). AVISO: o conteúdo tem acentos corrompidos (\"Ã§\", \"Ã£\", \"â€\"); provavelmente foi copiado de um arquivo lido na codificação errada. Reescreva com os acentos corretos.",
                if existed { "Sobrescrito" } else { "Criado" },
                p.display(),
                content.lines().count()
            ));
        }
        Ok(format!(
            "{} {} ({} linhas){enc_note}",
            if existed { "Sobrescrito" } else { "Criado" },
            p.display(),
            content.lines().count()
        ))
    }
}

#[async_trait]
impl Tool for EditFile {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "edit_file".into(),
            description: "Substitui um trecho exato de um arquivo. old_string precisa ser único no arquivo (inclua contexto) a menos que replace_all=true. Leia o arquivo antes.".into(),
            parameters: json!({"type":"object","properties":{
                "path":{"type":"string"},
                "old_string":{"type":"string","description":"Texto exato a substituir (com indentação)"},
                "new_string":{"type":"string"},
                "replace_all":{"type":"boolean"}
            },"required":["path","old_string","new_string"]}),
        }
    }
    fn category(&self) -> Category {
        Category::Write
    }
    fn subject(&self, a: &Value) -> String {
        a["path"].as_str().unwrap_or("").into()
    }
    async fn run(&self, a: Value, ctx: &ToolCtx) -> Result<String> {
        let p = ctx.resolve(arg_str(&a, "path")?);
        let old = arg_str(&a, "old_string")?;
        let new = arg_str(&a, "new_string")?;
        let s = tokio::fs::read_to_string(&p)
            .await
            .with_context(|| format!("não foi possível ler {}", p.display()))?;
        // tolera CRLF no arquivo quando o modelo manda LF
        let (s_norm, crlf) = if s.contains("\r\n") && !old.contains("\r\n") {
            (s.replace("\r\n", "\n"), true)
        } else {
            (s.clone(), false)
        };
        let n = s_norm.matches(old).count();
        if old.is_empty() {
            bail!("old_string vazio");
        }
        if n == 0 {
            bail!(
                "old_string não encontrado em {}. Releia o arquivo e copie o trecho exato.",
                p.display()
            );
        }
        let all = a["replace_all"].as_bool().unwrap_or(false);
        if n > 1 && !all {
            bail!("old_string aparece {n} vezes; inclua mais contexto ou use replace_all=true");
        }
        let mut out = if all {
            s_norm.replace(old, new)
        } else {
            s_norm.replacen(old, new, 1)
        };
        if crlf {
            out = out.replace('\n', "\r\n");
        }
        tokio::fs::write(&p, out).await?;
        Ok(format!(
            "Editado {} ({} substituição(ões))",
            p.display(),
            if all { n } else { 1 }
        ))
    }
}

#[async_trait]
impl Tool for ListDir {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "list_dir".into(),
            description: "Lista o conteúdo de uma pasta (arquivos com tamanho, pastas com /)."
                .into(),
            parameters: json!({"type":"object","properties":{"path":{"type":"string","description":"Padrão: diretório de trabalho"}}}),
        }
    }
    fn category(&self) -> Category {
        Category::Read
    }
    async fn run(&self, a: Value, ctx: &ToolCtx) -> Result<String> {
        let p = ctx.resolve(a["path"].as_str().unwrap_or("."));
        let mut rd = tokio::fs::read_dir(&p)
            .await
            .with_context(|| format!("não foi possível listar {}", p.display()))?;
        let mut items = vec![];
        while let Some(e) = rd.next_entry().await? {
            let md = e.metadata().await.ok();
            let name = e.file_name().to_string_lossy().to_string();
            if md.as_ref().map(|m| m.is_dir()).unwrap_or(false) {
                items.push(format!("{name}/"));
            } else {
                items.push(format!("{name}  ({} B)", md.map(|m| m.len()).unwrap_or(0)));
            }
        }
        items.sort();
        Ok(format!("{}:\n{}", p.display(), items.join("\n")))
    }
}

#[async_trait]
impl Tool for GlobTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "glob".into(),
            description: "Encontra arquivos por padrão glob (ex.: **/*.rs, src/**/*.tsx). Respeita .gitignore.".into(),
            parameters: json!({"type":"object","properties":{
                "pattern":{"type":"string"},"path":{"type":"string","description":"Pasta base (padrão: diretório de trabalho)"}
            },"required":["pattern"]}),
        }
    }
    fn category(&self) -> Category {
        Category::Read
    }
    async fn run(&self, a: Value, ctx: &ToolCtx) -> Result<String> {
        let base = ctx.resolve(a["path"].as_str().unwrap_or("."));
        let pat = arg_str(&a, "pattern")?.to_string();
        tokio::task::spawn_blocking(move || {
            let m = globset::Glob::new(&pat)?.compile_matcher();
            let mut hits: Vec<(std::time::SystemTime, String)> = vec![];
            for e in ignore::WalkBuilder::new(&base).build().flatten() {
                let r = e.path().strip_prefix(&base).unwrap_or(e.path());
                if e.path().is_file() && (m.is_match(r) || m.is_match(e.path())) {
                    let t = e
                        .metadata()
                        .ok()
                        .and_then(|m| m.modified().ok())
                        .unwrap_or(std::time::UNIX_EPOCH);
                    hits.push((t, rel(&base, e.path())));
                }
            }
            hits.sort_by(|a, b| b.0.cmp(&a.0));
            let n = hits.len();
            let mut out: Vec<String> = hits.into_iter().take(300).map(|h| h.1).collect();
            if n > 300 {
                out.push(format!("… {n} resultados no total"));
            }
            Ok(if out.is_empty() {
                "nenhum arquivo encontrado".into()
            } else {
                out.join("\n")
            })
        })
        .await?
    }
}

#[async_trait]
impl Tool for Grep {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "grep".into(),
            description: "Busca por regex no conteúdo dos arquivos (respeita .gitignore). Retorna arquivo:linha: texto.".into(),
            parameters: json!({"type":"object","properties":{
                "pattern":{"type":"string","description":"Expressão regular (sintaxe Rust)"},
                "path":{"type":"string"},
                "glob":{"type":"string","description":"Filtra arquivos, ex.: *.py"},
                "case_insensitive":{"type":"boolean"},
                "max_results":{"type":"integer"}
            },"required":["pattern"]}),
        }
    }
    fn category(&self) -> Category {
        Category::Read
    }
    async fn run(&self, a: Value, ctx: &ToolCtx) -> Result<String> {
        let base = ctx.resolve(a["path"].as_str().unwrap_or("."));
        let re = regex::RegexBuilder::new(arg_str(&a, "pattern")?)
            .case_insensitive(a["case_insensitive"].as_bool().unwrap_or(false))
            .build()?;
        let gl = a["glob"]
            .as_str()
            .map(|g| globset::Glob::new(g).map(|g| g.compile_matcher()))
            .transpose()?;
        let max = a["max_results"].as_u64().unwrap_or(200) as usize;
        tokio::task::spawn_blocking(move || {
            let mut out = vec![];
            let walker: Box<dyn Iterator<Item = std::path::PathBuf>> = if base.is_file() {
                Box::new(std::iter::once(base.clone()))
            } else {
                Box::new(
                    ignore::WalkBuilder::new(&base)
                        .build()
                        .flatten()
                        .map(|e| e.into_path())
                        .filter(|p| p.is_file()),
                )
            };
            'files: for p in walker {
                if let Some(g) = &gl {
                    if !g.is_match(p.file_name().unwrap_or_default()) && !g.is_match(&p) {
                        continue;
                    }
                }
                let Ok(s) = std::fs::read_to_string(&p) else {
                    continue;
                };
                for (i, l) in s.lines().enumerate() {
                    if re.is_match(l) {
                        out.push(format!(
                            "{}:{}: {}",
                            rel(&base, &p),
                            i + 1,
                            truncate(l.trim(), 300)
                        ));
                        if out.len() >= max {
                            out.push("… (limite de resultados)".into());
                            break 'files;
                        }
                    }
                }
            }
            Ok(if out.is_empty() {
                "nenhuma ocorrência".into()
            } else {
                out.join("\n")
            })
        })
        .await?
    }
}

#[async_trait]
impl Tool for FindFiles {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "find_files".into(),
            description: "Procura arquivos ou pastas pelo nome em qualquer lugar do sistema (padrão: pasta do usuário; no Windows use root='C:\\\\' ou 'D:\\\\' para um disco inteiro). Aceita glob no nome, ex.: *.gguf, relatorio*.pdf".into(),
            parameters: json!({"type":"object","properties":{
                "name":{"type":"string","description":"Nome ou glob (sem diferenciar maiúsculas)"},
                "root":{"type":"string"},
                "max_results":{"type":"integer"},
                "timeout_secs":{"type":"integer","description":"Padrão 30"}
            },"required":["name"]}),
        }
    }
    fn category(&self) -> Category {
        Category::Read
    }
    async fn run(&self, a: Value, ctx: &ToolCtx) -> Result<String> {
        let root = a["root"]
            .as_str()
            .map(|r| ctx.resolve(r))
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| ctx.cwd.clone());
        let name = arg_str(&a, "name")?.to_lowercase();
        let pat = if name.contains('*') || name.contains('?') {
            name.clone()
        } else {
            format!("*{name}*")
        };
        let m = globset::GlobBuilder::new(&pat)
            .case_insensitive(true)
            .build()?
            .compile_matcher();
        let max = a["max_results"].as_u64().unwrap_or(100) as usize;
        let deadline = Duration::from_secs(a["timeout_secs"].as_u64().unwrap_or(30));
        tokio::task::spawn_blocking(move || {
            let start = Instant::now();
            let mut out = vec![];
            let skip = [
                "node_modules",
                ".git",
                "$recycle.bin",
                "windows",
                "appdata",
                "proc",
                "sys",
                "target",
                ".cache",
            ];
            let w = ignore::WalkBuilder::new(&root)
                .hidden(false)
                .git_ignore(false)
                .ignore(false)
                .filter_entry(move |e| {
                    !skip.contains(&e.file_name().to_string_lossy().to_lowercase().as_str())
                })
                .build();
            let mut timed_out = false;
            for e in w.flatten() {
                if start.elapsed() > deadline {
                    timed_out = true;
                    break;
                }
                if m.is_match(e.file_name()) {
                    out.push(e.path().display().to_string());
                    if out.len() >= max {
                        break;
                    }
                }
            }
            let mut s = if out.is_empty() {
                "nada encontrado".to_string()
            } else {
                out.join("\n")
            };
            if timed_out {
                s.push_str("\n… (tempo esgotado; refine o root ou aumente timeout_secs)");
            }
            Ok(s)
        })
        .await?
    }
}

#[async_trait]
impl Tool for MakeDir {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "make_dir".into(),
            description: "Cria uma pasta (e as pastas pai que faltarem).".into(),
            parameters: json!({"type":"object","properties":{"path":{"type":"string"}},"required":["path"]}),
        }
    }
    fn category(&self) -> Category {
        Category::Write
    }
    fn subject(&self, a: &Value) -> String {
        a["path"].as_str().unwrap_or("").into()
    }
    async fn run(&self, a: Value, ctx: &ToolCtx) -> Result<String> {
        let p = ctx.resolve(arg_str(&a, "path")?);
        tokio::fs::create_dir_all(&p).await?;
        Ok(format!("Pasta criada: {}", p.display()))
    }
}


/// Ajusta codificação e quebras de linha pelo tipo de arquivo, para abrir certo no Windows:
/// .bat/.cmd com CRLF (e chcp 65001 se houver acentos), .ps1 e .csv com BOM UTF-8 quando há acentos.
pub fn encode_for_ext(p: &std::path::Path, content: &str, appending: bool) -> (String, String) {
    let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let non_ascii = !content.is_ascii();
    let crlf = |s: &str| s.replace("\r\n", "\n").replace('\n', "\r\n");
    match ext.as_str() {
        "bat" | "cmd" => {
            let mut c = crlf(content);
            let mut note = " · quebras de linha CRLF (padrão do Windows)".to_string();
            if non_ascii && !appending && !c.to_lowercase().contains("chcp 65001") {
                let (first, rest) = if c.to_lowercase().starts_with("@echo off") {
                    let i = c.find("\r\n").map(|i| i + 2).unwrap_or(c.len());
                    (c[..i].to_string(), c[i..].to_string())
                } else {
                    (String::new(), c.clone())
                };
                c = format!("{first}{}chcp 65001 >nul\r\n{rest}", if first.is_empty() { "" } else { "" });
                note.push_str(" · acrescentei `chcp 65001 >nul` para os acentos aparecerem no console");
            }
            (c, note)
        }
        "ps1" | "psm1" | "psd1" if non_ascii && !appending && !content.starts_with('\u{feff}') => (
            format!("\u{feff}{}", crlf(content)),
            " · salvo em UTF-8 com BOM (o Windows PowerShell 5.1 lê acentos errado sem ele)".into(),
        ),
        "csv" if non_ascii && !appending && !content.starts_with('\u{feff}') => (
            format!("\u{feff}{content}"),
            " · salvo em UTF-8 com BOM (o Excel abre os acentos certo)".into(),
        ),
        "reg" => (crlf(content), " · CRLF".into()),
        _ => (content.to_string(), String::new()),
    }
}

#[cfg(test)]
mod enc_tests {
    use super::encode_for_ext;
    use std::path::Path;
    #[test]
    fn bat_and_ps1() {
        let (c, _) = encode_for_ext(Path::new("a.bat"), "@echo off\necho Olá\n", false);
        assert_eq!(c, "@echo off\r\nchcp 65001 >nul\r\necho Olá\r\n");
        let (c, _) = encode_for_ext(Path::new("a.ps1"), "Write-Host 'ação'", false);
        assert!(c.starts_with('\u{feff}'));
        let (c, n) = encode_for_ext(Path::new("a.txt"), "olá", false);
        assert_eq!(c, "olá");
        assert!(n.is_empty());
    }
}
