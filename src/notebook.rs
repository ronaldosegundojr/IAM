//! Notebooks (RAG, estilo NotebookLM): coleções de fontes (PDF, DOCX, PPTX, planilhas, HTML, texto,
//! código, imagens descritas pelo modelo de visão) divididas em trechos e indexadas em disco.
//!
//! Busca híbrida: BM25 (sempre, sem modelo) + embeddings (quando `roles.embedding` está definido),
//! combinadas por Reciprocal Rank Fusion. O agente recebe a cada pergunta só os trechos mais
//! relevantes que cabem no espaço livre do contexto e pode ler mais com notebook_search/notebook_read.
//!
//! ~/.iam/notebooks/<id>/notebook.json   metadados e fontes
//!                       files/<fonte>.<ext> cópia do arquivo original
//!                       chunks/<fonte>.json trechos
//!                       emb/<fonte>.f32     vetores (f32 little-endian, dimensão em Source.dim)

use crate::config::Config;
use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const CHUNK_CHARS: usize = 1800;
const OVERLAP_CHARS: usize = 250;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Source {
    pub id: String,
    pub name: String,
    pub kind: String,
    #[serde(default)]
    pub bytes: u64,
    #[serde(default)]
    pub pages: usize,
    #[serde(default)]
    pub chars: usize,
    #[serde(default)]
    pub chunks: usize,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default)]
    pub added: String,
    /// dimensão dos vetores (0 = sem embeddings)
    #[serde(default)]
    pub dim: usize,
    #[serde(default)]
    pub embed_model: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
}
fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NbMeta {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub created: String,
    #[serde(default)]
    pub sources: Vec<Source>,
    /// muda a cada alteração (invalida o índice em memória)
    #[serde(default)]
    pub rev: u64,
    #[serde(default)]
    pub description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Chunk {
    pub source: String,
    pub idx: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heading: Option<String>,
    pub text: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Hit {
    pub notebook: String,
    pub source_id: String,
    pub source: String,
    pub idx: usize,
    pub page: Option<usize>,
    pub heading: Option<String>,
    pub text: String,
    pub score: f32,
}

impl Hit {
    pub fn label(&self) -> String {
        let mut s = self.source.clone();
        if let Some(p) = self.page {
            s.push_str(&format!(" · p. {p}"));
        }
        if let Some(h) = &self.heading {
            s.push_str(&format!(" · {}", crate::types::truncate(h, 60)));
        }
        s.push_str(&format!(" · trecho {}", self.idx + 1));
        s
    }
}

pub fn root() -> PathBuf {
    crate::config::iam_home().join("notebooks")
}

fn now() -> String {
    chrono::Local::now().to_rfc3339()
}

fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in fold(s).chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let out = out.trim_matches('-').to_string();
    if out.is_empty() {
        "notebook".into()
    } else {
        out.chars().take(40).collect()
    }
}

/// Minúsculas e sem acentos.
pub fn fold(s: &str) -> String {
    s.chars()
        .flat_map(|c| c.to_lowercase())
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            'ñ' => 'n',
            c => c,
        })
        .collect()
}

// ---------------------------------------------------------------- armazenamento

pub fn list() -> Vec<NbMeta> {
    let mut v = vec![];
    if let Ok(rd) = std::fs::read_dir(root()) {
        for e in rd.flatten() {
            if let Ok(m) = read_meta(&e.path()) {
                v.push(m);
            }
        }
    }
    v.sort_by(|a, b| b.created.cmp(&a.created));
    v
}

fn read_meta(dir: &Path) -> Result<NbMeta> {
    let s = std::fs::read_to_string(dir.join("notebook.json"))?;
    Ok(serde_json::from_str(&s)?)
}

fn save_meta(m: &mut NbMeta) -> Result<()> {
    m.rev += 1;
    let dir = root().join(&m.id);
    std::fs::create_dir_all(&dir)?;
    let tmp = dir.join("notebook.json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(m)?)?;
    std::fs::rename(tmp, dir.join("notebook.json"))?;
    Ok(())
}

pub fn create(name: &str) -> Result<NbMeta> {
    let name = name.trim();
    if name.is_empty() {
        bail!("dê um nome ao notebook");
    }
    if let Ok(m) = find(name) {
        return Ok(m);
    }
    let id = format!(
        "{}-{}",
        slug(name),
        &uuid::Uuid::new_v4().simple().to_string()[..6]
    );
    let mut m = NbMeta {
        id,
        name: name.into(),
        created: now(),
        sources: vec![],
        rev: 0,
        description: String::new(),
    };
    for d in ["files", "chunks", "emb"] {
        std::fs::create_dir_all(root().join(&m.id).join(d))?;
    }
    save_meta(&mut m)?;
    Ok(m)
}

/// Por id, nome exato ou trecho único do nome.
pub fn find(key: &str) -> Result<NbMeta> {
    let all = list();
    let k = fold(key.trim());
    if let Some(m) = all.iter().find(|m| m.id == key || fold(&m.name) == k) {
        return Ok(m.clone());
    }
    let parts: Vec<&NbMeta> = all
        .iter()
        .filter(|m| fold(&m.name).contains(&k) || m.id.contains(&k))
        .collect();
    match parts.len() {
        1 => Ok(parts[0].clone()),
        0 => bail!("notebook '{key}' não encontrado (iam nb list)"),
        _ => bail!(
            "'{key}' é ambíguo: {}",
            parts.iter().map(|m| m.name.as_str()).collect::<Vec<_>>().join(", ")
        ),
    }
}

pub fn delete(key: &str) -> Result<String> {
    let m = find(key)?;
    std::fs::remove_dir_all(root().join(&m.id))?;
    Ok(m.name)
}

pub fn rename(key: &str, name: &str) -> Result<NbMeta> {
    let mut m = find(key)?;
    m.name = name.trim().into();
    save_meta(&mut m)?;
    Ok(m)
}

pub fn set_enabled(key: &str, source: &str, on: bool) -> Result<NbMeta> {
    let mut m = find(key)?;
    let s = find_source(&mut m, source)?;
    s.enabled = on;
    save_meta(&mut m)?;
    Ok(m)
}

fn find_source<'a>(m: &'a mut NbMeta, key: &str) -> Result<&'a mut Source> {
    let k = fold(key);
    let idx = m
        .sources
        .iter()
        .position(|s| s.id == key || fold(&s.name) == k)
        .or_else(|| m.sources.iter().position(|s| fold(&s.name).contains(&k)))
        .ok_or_else(|| anyhow!("fonte '{key}' não encontrada"))?;
    Ok(&mut m.sources[idx])
}

pub fn remove_source(key: &str, source: &str) -> Result<NbMeta> {
    let mut m = find(key)?;
    let s = find_source(&mut m, source)?.clone();
    let dir = root().join(&m.id);
    let _ = std::fs::remove_file(dir.join("chunks").join(format!("{}.json", s.id)));
    let _ = std::fs::remove_file(dir.join("emb").join(format!("{}.f32", s.id)));
    if let Ok(rd) = std::fs::read_dir(dir.join("files")) {
        for e in rd.flatten() {
            if e.file_name().to_string_lossy().starts_with(&format!("{}.", s.id)) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    m.sources.retain(|x| x.id != s.id);
    save_meta(&mut m)?;
    Ok(m)
}

pub fn load_chunks(nb: &str, source: &str) -> Result<Vec<Chunk>> {
    let p = root().join(nb).join("chunks").join(format!("{source}.json"));
    Ok(serde_json::from_str(&std::fs::read_to_string(&p)?)?)
}

// ---------------------------------------------------------------- extração

/// Partes de um documento: (página/slide/planilha, título, texto).
pub struct Extracted {
    pub kind: String,
    pub parts: Vec<(Option<usize>, Option<String>, String)>,
    pub note: Option<String>,
    /// PDFs: número total de páginas (as que faltam em `parts` não têm texto)
    pub total_pages: usize,
}

pub const SUPPORTED: &[&str] = &[
    "pdf", "docx", "pptx", "xlsx", "xlsm", "xls", "ods", "csv", "tsv", "txt", "md", "markdown",
    "html", "htm", "json", "xml", "yaml", "yml", "toml", "rtf", "log", "srt", "vtt", "ipynb",
    "rs", "py", "js", "ts", "tsx", "jsx", "java", "c", "cpp", "h", "hpp", "cs", "go", "rb", "php",
    "sql", "sh", "ps1", "css", "scss", "vue", "svelte", "kt", "swift", "lua", "gd", "ini", "cfg",
    "png", "jpg", "jpeg", "webp", "gif", "bmp",
];

pub fn extract(path: &Path) -> Result<Extracted> {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "pdf" => extract_pdf(path),
        "docx" => {
            let xml = zip_entry(path, "word/document.xml")?;
            Ok(Extracted {
                kind: "docx".into(),
                parts: vec![(None, None, ooxml_text(&xml, "w:p", "w:t"))],
                note: None,
                total_pages: 0
            })
        }
        "pptx" => {
            let mut parts = vec![];
            let f = std::fs::File::open(path)?;
            let mut z = zip::ZipArchive::new(f)?;
            let mut names: Vec<(usize, String)> = (0..z.len())
                .filter_map(|i| z.by_index(i).ok().map(|e| e.name().to_string()))
                .filter_map(|n| {
                    let num = n
                        .strip_prefix("ppt/slides/slide")?
                        .strip_suffix(".xml")?
                        .parse()
                        .ok()?;
                    Some((num, n))
                })
                .collect();
            names.sort();
            for (num, n) in names {
                let mut s = String::new();
                std::io::Read::read_to_string(&mut z.by_name(&n)?, &mut s)?;
                let t = ooxml_text(&s, "a:p", "a:t");
                if !t.trim().is_empty() {
                    parts.push((Some(num), Some(format!("slide {num}")), t));
                }
            }
            Ok(Extracted {
                kind: "pptx".into(),
                parts,
                note: None,
                total_pages: 0
            })
        }
        "xlsx" | "xlsm" | "xls" | "ods" => {
            let t = crate::docs::read_spreadsheet(path, 200_000)?;
            Ok(Extracted {
                kind: "planilha".into(),
                parts: vec![(None, None, t)],
                note: None,
                total_pages: 0
            })
        }
        "html" | "htm" => {
            let raw = std::fs::read(path)?;
            let t = html2text::from_read(&raw[..], 120);
            Ok(Extracted {
                kind: "html".into(),
                parts: vec![(None, None, t)],
                note: None,
                total_pages: 0
            })
        }
        "ipynb" => {
            let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path)?)?;
            let mut t = String::new();
            for c in v["cells"].as_array().cloned().unwrap_or_default() {
                let src = match &c["source"] {
                    serde_json::Value::Array(a) => a.iter().filter_map(|x| x.as_str()).collect::<String>(),
                    x => x.as_str().unwrap_or("").to_string(),
                };
                t.push_str(&format!("\n[{}]\n{src}\n", c["cell_type"].as_str().unwrap_or("")));
            }
            Ok(Extracted {
                kind: "notebook".into(),
                parts: vec![(None, None, t)],
                note: None,
                total_pages: 0
            })
        }
        e if crate::tools::vision::IMAGE_EXT.contains(&e) => Ok(Extracted {
            kind: "imagem".into(),
            parts: vec![],
            note: Some("imagem: precisa do modelo de visão para virar texto".into()),
                total_pages: 0
        }),
        _ => {
            let bytes = std::fs::read(path)?;
            if bytes.iter().take(8000).any(|b| *b == 0) {
                bail!("arquivo binário sem leitor ({ext})");
            }
            let mut t = String::from_utf8_lossy(&bytes).to_string();
            if ext == "rtf" {
                t = strip_rtf(&t);
            }
            let kind = if ["md", "markdown", "txt", "log", "srt", "vtt", "rtf"].contains(&ext.as_str()) {
                "texto"
            } else if ["csv", "tsv", "json", "xml", "yaml", "yml", "toml", "ini", "cfg"].contains(&ext.as_str()) {
                "dados"
            } else {
                "código"
            };
            Ok(Extracted {
                kind: kind.into(),
                parts: vec![(None, None, t)],
                note: None,
                total_pages: 0
            })
        }
    }
}

fn extract_pdf(path: &Path) -> Result<Extracted> {
    let bytes = std::fs::read(path)?;
    let cfg = Config::load_global().unwrap_or_default();
    let total_pages = crate::ocr::page_count(&cfg, &bytes);
    // PDFium (se instalado com `iam ocr install`) lê qualquer PDF que o Chrome abre
    if let Some(pages) = crate::ocr::pdfium_text(&cfg, &bytes) {
        let parts: Vec<_> = pages
            .into_iter()
            .enumerate()
            .map(|(i, p)| (Some(i + 1), None, p))
            .filter(|p| !p.2.trim().is_empty())
            .collect();
        return Ok(Extracted {
            kind: "pdf".into(),
            parts,
            note: None,
            total_pages,
        });
    }
    // pdftotext (poppler) costuma extrair melhor; o leitor embutido é a alternativa
    if which::which("pdftotext").is_ok() {
        if let Ok(out) = std::process::Command::new("pdftotext")
            .args(["-layout", "-enc", "UTF-8"])
            .arg(path)
            .arg("-")
            .output()
        {
            if out.status.success() {
                let s = String::from_utf8_lossy(&out.stdout).to_string();
                let pages: Vec<(Option<usize>, Option<String>, String)> = s
                    .split('\x0c')
                    .enumerate()
                    .map(|(i, p)| (Some(i + 1), None, p.to_string()))
                    .filter(|p| !p.2.trim().is_empty())
                    .collect();
                if !pages.is_empty() {
                    return Ok(Extracted {
                        kind: "pdf".into(),
                        parts: pages,
                        note: None,
                total_pages
                    });
                }
            }
        }
    }
    let r = std::panic::catch_unwind(|| pdf_extract::extract_text_from_mem_by_pages(&bytes));
    let pages = match r {
        Ok(Ok(p)) => p,
        Ok(Err(e)) => {
            let s = e.to_string();
            if s.contains("decrypt") || s.contains("password") || s.contains("encrypt") {
                bail!("PDF protegido por senha. Abra-o num leitor de PDF, imprima/salve como PDF sem senha e adicione a cópia");
            }
            bail!("não consegui ler o PDF: {e}")
        }
        Err(_) => bail!("o leitor de PDF falhou neste arquivo (formato incomum); instale o poppler (pdftotext) para tentar de novo"),
    };
    let parts: Vec<_> = pages
        .into_iter()
        .enumerate()
        .map(|(i, p)| (Some(i + 1), None, p))
        .filter(|p| !p.2.trim().is_empty())
        .collect();
    let note = parts
        .is_empty()
        .then(|| "PDF sem texto (escaneado): adicione-o a um notebook para ler com OCR".to_string());
    Ok(Extracted {
        kind: "pdf".into(),
        parts,
        note,
                total_pages
    })
}

fn zip_entry(path: &Path, name: &str) -> Result<String> {
    let f = std::fs::File::open(path)?;
    let mut z = zip::ZipArchive::new(f).context("arquivo Office inválido")?;
    let mut s = String::new();
    std::io::Read::read_to_string(&mut z.by_name(name)?, &mut s)?;
    Ok(s)
}

/// Texto de XML do Office: um parágrafo por <para>, juntando os <run>.
fn ooxml_text(xml: &str, para: &str, run: &str) -> String {
    let re_p = regex::Regex::new(&format!(r"(?s)<{para}[ >].*?</{para}>|<{para}/>")).unwrap();
    let re_t = regex::Regex::new(&format!(r"(?s)<{run}(?: [^>]*)?>(.*?)</{run}>")).unwrap();
    let mut out = String::new();
    for p in re_p.find_iter(xml) {
        let p = p.as_str();
        let mut line = String::new();
        for c in re_t.captures_iter(p) {
            line.push_str(&c[1]);
        }
        // tabulações e quebras dentro do parágrafo
        if p.contains("<w:tab/>") && line.is_empty() {
            line.push('\t');
        }
        let line = unescape_xml(&line);
        let heading = p.contains("w:val=\"Heading") || p.contains("w:val=\"Ttulo") || p.contains("w:val=\"Title");
        if heading && !line.trim().is_empty() {
            out.push_str(&format!("\n# {}\n", line.trim()));
        } else {
            out.push_str(&line);
            out.push('\n');
        }
    }
    out
}

fn unescape_xml(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

fn strip_rtf(s: &str) -> String {
    let re = regex::Regex::new(r"\\[a-z]+-?\d* ?|[{}]").unwrap();
    re.replace_all(s, "").to_string()
}

// ---------------------------------------------------------------- trechos

/// Divide em trechos de ~CHUNK_CHARS respeitando parágrafos, com sobreposição, guardando a página
/// e o último título visto (linhas "# ..." de markdown).
pub fn chunk(source: &str, parts: &[(Option<usize>, Option<String>, String)]) -> Vec<Chunk> {
    let mut out: Vec<Chunk> = vec![];
    let mut heading: Option<String> = None;
    for (page, title, text) in parts {
        if title.is_some() {
            heading = title.clone();
        }
        let mut buf = String::new();
        let mut buf_heading = heading.clone();
        let flush = |buf: &mut String, h: &Option<String>, out: &mut Vec<Chunk>| {
            let t = buf.trim();
            if t.chars().filter(|c| c.is_alphanumeric()).count() >= 3 {
                out.push(Chunk {
                    source: source.into(),
                    idx: out.len(),
                    page: *page,
                    heading: h.clone(),
                    text: t.to_string(),
                });
            }
            // sobreposição: guarda o fim do trecho anterior
            let keep = if buf.len() > OVERLAP_CHARS {
                let mut cut = buf.len() - OVERLAP_CHARS;
                while !buf.is_char_boundary(cut) {
                    cut += 1;
                }
                let tail = &buf[cut..];
                let tail = tail.find(char::is_whitespace).map(|i| &tail[i..]).unwrap_or(tail);
                tail.trim_start().to_string()
            } else {
                String::new()
            };
            *buf = keep;
        };
        for para in split_paragraphs(text) {
            let p = para.trim_end();
            if let Some(h) = p.trim_start().strip_prefix('#') {
                let h = h.lines().next().unwrap_or("").trim_start_matches('#').trim();
                if !h.is_empty() && h.len() < 200 {
                    heading = Some(h.to_string());
                    if buf.trim().is_empty() {
                        buf_heading = heading.clone();
                    }
                }
            }
            if buf.len() + p.len() + 1 > CHUNK_CHARS && buf.trim().len() > OVERLAP_CHARS {
                flush(&mut buf, &buf_heading, &mut out);
                buf_heading = heading.clone();
            }
            if p.len() > CHUNK_CHARS {
                // parágrafo enorme (tabela, código sem linhas em branco): corta em pedaços
                let mut rest = p;
                while !rest.is_empty() {
                    let mut cut = CHUNK_CHARS.min(rest.len());
                    while !rest.is_char_boundary(cut) {
                        cut -= 1;
                    }
                    if cut < rest.len() {
                        if let Some(nl) = rest[..cut].rfind('\n') {
                            if nl > CHUNK_CHARS / 2 {
                                cut = nl + 1;
                            }
                        }
                    }
                    buf.push_str(&rest[..cut]);
                    rest = &rest[cut..];
                    if !rest.is_empty() {
                        flush(&mut buf, &buf_heading, &mut out);
                        buf_heading = heading.clone();
                    }
                }
                buf.push('\n');
            } else {
                buf.push_str(p);
                buf.push('\n');
            }
        }
        // cada página fecha seu último trecho (mantém o número da página certo)
        let before = buf.clone();
        flush(&mut buf, &buf_heading, &mut out);
        if before.trim().chars().filter(|c| c.is_alphanumeric()).count() < 3 {
            buf.clear();
        }
        buf.clear();
    }
    for (i, c) in out.iter_mut().enumerate() {
        c.idx = i;
    }
    out
}

fn split_paragraphs(t: &str) -> Vec<String> {
    let mut v = vec![];
    let mut cur = String::new();
    for line in t.lines() {
        if line.trim().is_empty() {
            if !cur.trim().is_empty() {
                v.push(std::mem::take(&mut cur));
            }
            cur.clear();
        } else {
            cur.push_str(line);
            cur.push('\n');
        }
    }
    if !cur.trim().is_empty() {
        v.push(cur);
    }
    v
}

// ---------------------------------------------------------------- adicionar fontes

/// Adiciona um arquivo do disco. `describe` transforma imagens em texto (modelo de visão), se houver.
pub async fn add_file(
    key: &str,
    path: &Path,
    display_name: Option<&str>,
    describe: Option<&crate::tools::ToolCtx>,
) -> Result<Source> {
    let mut m = find(key)?;
    let name = display_name
        .map(String::from)
        .unwrap_or_else(|| path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default());
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_else(|| "txt".into());
    let sid = format!("s{}", &uuid::Uuid::new_v4().simple().to_string()[..10]);
    let dir = root().join(&m.id);
    for d in ["files", "chunks", "emb"] {
        std::fs::create_dir_all(dir.join(d))?;
    }
    let stored = dir.join("files").join(format!("{sid}.{ext}"));
    std::fs::copy(path, &stored).with_context(|| format!("não consegui copiar {}", path.display()))?;
    let p2 = stored.clone();
    let mut ex = tokio::task::spawn_blocking(move || extract(&p2)).await??;
    if ex.kind == "pdf" && ex.total_pages > 0 {
        ocr_missing_pages(&m.id, &name, &stored, &mut ex, describe).await;
    }
    if ex.kind == "imagem" {
        if let Some(ctx) = describe {
            match crate::tools::vision::describe(
                ctx,
                &[stored.display().to_string()],
                "Transcreva todo o texto visível e descreva em detalhe o conteúdo desta imagem (gráficos, tabelas, diagramas, pessoas, objetos), em português.",
            )
            .await
            {
                Ok((t, _)) => {
                    ex.parts = vec![(None, None, t)];
                    ex.note = None;
                }
                Err(e) => ex.note = Some(format!("imagem não descrita: {e}")),
            }
        }
    }
    let chunks = chunk(&sid, &ex.parts);
    let chars: usize = ex.parts.iter().map(|p| p.2.len()).sum();
    std::fs::write(
        dir.join("chunks").join(format!("{sid}.json")),
        serde_json::to_string(&chunks)?,
    )?;
    let src = Source {
        id: sid,
        name: name.clone(),
        kind: ex.kind,
        bytes: std::fs::metadata(path).map(|x| x.len()).unwrap_or(0),
        pages: ex.parts.iter().filter_map(|p| p.0).max().unwrap_or(0),
        chars,
        chunks: chunks.len(),
        enabled: true,
        added: now(),
        dim: 0,
        embed_model: None,
        note: ex.note.or_else(|| chunks.is_empty().then(|| "nenhum texto encontrado".into())),
    };
    // reabre os metadados: outra fonte pode ter sido adicionada enquanto este arquivo era lido
    m = find(&m.id)?;
    m.sources.retain(|s| s.name != name);
    m.sources.push(src.clone());
    save_meta(&mut m)?;
    Ok(src)
}

/// OCR das páginas sem texto (PDF escaneado ou misto).
async fn ocr_missing_pages(
    nb: &str,
    name: &str,
    pdf: &Path,
    ex: &mut Extracted,
    ctx: Option<&crate::tools::ToolCtx>,
) {
    let cfg = ctx
        .map(|c| (*c.cfg).clone())
        .unwrap_or_else(|| Config::load_global().unwrap_or_default());
    let alnum = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).count();
    let have: std::collections::HashSet<usize> = ex
        .parts
        .iter()
        .filter(|p| alnum(&p.2) >= cfg.ocr.min_chars)
        .filter_map(|p| p.0)
        .collect();
    let need: Vec<usize> = (1..=ex.total_pages).filter(|n| !have.contains(n)).collect();
    if need.is_empty() {
        return;
    }
    let why = match crate::ocr::engine(&cfg, ctx.is_some()) {
        Ok(_) => None,
        Err(e) => Some(e),
    };
    if let Some(why) = why {
        ex.note = Some(format!(
            "{} de {} páginas são imagem (escaneadas) e ficaram sem texto: {why}. Veja `iam ocr`",
            need.len(),
            ex.total_pages
        ));
        return;
    }
    let key = nb.to_string();
    let nm = name.to_string();
    let prog = move |d: usize, t: usize| set_ocr_progress(&key, &nm, d, t);
    match crate::ocr::ocr_pdf(&cfg, ctx, pdf, &need, &prog).await {
        Ok(r) => {
            let got: Vec<usize> = r.pages.iter().filter(|p| alnum(&p.1) > 0).map(|p| p.0).collect();
            ex.parts.retain(|p| !p.0.map(|n| got.contains(&n)).unwrap_or(false));
            for (n, t) in r.pages {
                if alnum(&t) > 0 {
                    ex.parts.push((Some(n), None, t));
                }
            }
            ex.parts.sort_by_key(|p| p.0.unwrap_or(0));
            ex.kind = if have.is_empty() { "pdf escaneado".into() } else { "pdf + OCR".into() };
            ex.note = Some(format!(
                "OCR em {} página(s) ({} + {}){}",
                got.len(),
                r.renderer,
                r.engine,
                if r.failed.is_empty() {
                    String::new()
                } else {
                    format!("; sem leitura nas páginas {:?}", r.failed)
                }
            ));
        }
        Err(e) => {
            ex.note = Some(format!("{} página(s) escaneadas e o OCR falhou: {e:#}", need.len()));
        }
    }
    clear_ocr_progress(nb);
}

fn ocr_prog() -> &'static Mutex<HashMap<String, (String, usize, usize)>> {
    static P: std::sync::OnceLock<Mutex<HashMap<String, (String, usize, usize)>>> = std::sync::OnceLock::new();
    P.get_or_init(Default::default)
}
fn set_ocr_progress(nb: &str, name: &str, done: usize, total: usize) {
    ocr_prog().lock().unwrap().insert(nb.into(), (name.into(), done, total));
}
fn clear_ocr_progress(nb: &str) {
    ocr_prog().lock().unwrap().remove(nb);
}
/// (fonte, páginas feitas, total) do OCR em andamento no notebook.
pub fn ocr_progress(nb: &str) -> Option<(String, usize, usize)> {
    ocr_prog().lock().unwrap().get(nb).cloned()
}

/// Adiciona um texto colado (ou o conteúdo de uma página web já baixada).
pub async fn add_text(key: &str, name: &str, text: &str) -> Result<Source> {
    let tmp = std::env::temp_dir().join(format!("iam-nb-{}.md", uuid::Uuid::new_v4().simple()));
    std::fs::write(&tmp, text)?;
    let r = add_file(key, &tmp, Some(name), None).await;
    let _ = std::fs::remove_file(tmp);
    r
}

// ---------------------------------------------------------------- índice e busca

const STOP: &[&str] = &[
    "a", "o", "as", "os", "de", "da", "do", "das", "dos", "e", "em", "no", "na", "nos", "nas", "um",
    "uma", "uns", "umas", "para", "por", "com", "sem", "que", "se", "ao", "aos", "ou", "como",
    "mais", "mas", "foi", "ser", "sao", "esta", "este", "isso", "isto", "essa", "esse", "qual",
    "quais", "sobre", "the", "of", "and", "to", "in", "is", "it", "for", "on", "with", "as", "by",
    "an", "be", "are", "was", "this", "that", "from", "at", "or", "what", "which", "how",
];

pub fn tokens(s: &str) -> Vec<String> {
    fold(s)
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.len() > 1 && !STOP.contains(w))
        .map(|w| {
            // radical simples: plural e algumas terminações comuns em português/inglês
            let w = w.to_string();
            for suf in ["coes", "soes", "mente", "ções", "ing", "es", "s"] {
                if w.len() > suf.len() + 3 && w.ends_with(suf) {
                    return w[..w.len() - suf.len()].to_string();
                }
            }
            w
        })
        .collect()
}

struct Index {
    chunks: Vec<(String, String, Chunk)>, // (notebook, nome da fonte, trecho)
    tf: Vec<HashMap<String, u16>>,
    len: Vec<u32>,
    df: HashMap<String, u32>,
    avgdl: f32,
    emb: Vec<Option<Vec<f32>>>,
    emb_model: Option<String>,
}

type Cache = Mutex<HashMap<String, Arc<Index>>>;
fn cache() -> &'static Cache {
    static C: std::sync::OnceLock<Cache> = std::sync::OnceLock::new();
    C.get_or_init(Default::default)
}

fn load_index(ids: &[String]) -> Result<Arc<Index>> {
    let metas: Vec<NbMeta> = ids.iter().map(|i| find(i)).collect::<Result<_>>()?;
    let key = metas
        .iter()
        .map(|m| format!("{}:{}", m.id, m.rev))
        .collect::<Vec<_>>()
        .join("|");
    if let Some(i) = cache().lock().unwrap().get(&key) {
        return Ok(i.clone());
    }
    let mut chunks = vec![];
    let mut emb = vec![];
    let mut emb_model = None;
    for m in &metas {
        for s in m.sources.iter().filter(|s| s.enabled) {
            let cs = load_chunks(&m.id, &s.id).unwrap_or_default();
            let vecs = if s.dim > 0 {
                read_vectors(&root().join(&m.id).join("emb").join(format!("{}.f32", s.id)), s.dim)
                    .ok()
                    .filter(|v| v.len() == cs.len())
            } else {
                None
            };
            if vecs.is_some() {
                emb_model = s.embed_model.clone();
            }
            for (i, c) in cs.into_iter().enumerate() {
                emb.push(vecs.as_ref().map(|v| v[i].clone()));
                chunks.push((m.id.clone(), s.name.clone(), c));
            }
        }
    }
    let mut tf = Vec::with_capacity(chunks.len());
    let mut len = Vec::with_capacity(chunks.len());
    let mut df: HashMap<String, u32> = HashMap::new();
    for (_, name, c) in &chunks {
        let mut h: HashMap<String, u16> = HashMap::new();
        let text = format!("{} {} {}", name, c.heading.as_deref().unwrap_or(""), c.text);
        let toks = tokens(&text);
        len.push(toks.len() as u32);
        for t in toks {
            *h.entry(t).or_default() += 1;
        }
        for k in h.keys() {
            *df.entry(k.clone()).or_default() += 1;
        }
        tf.push(h);
    }
    let avgdl = if len.is_empty() {
        1.0
    } else {
        len.iter().map(|x| *x as f32).sum::<f32>() / len.len() as f32
    };
    let idx = Arc::new(Index {
        chunks,
        tf,
        len,
        df,
        avgdl,
        emb,
        emb_model,
    });
    let mut c = cache().lock().unwrap();
    if c.len() > 16 {
        c.clear();
    }
    c.insert(key, idx.clone());
    Ok(idx)
}

fn bm25(idx: &Index, q: &[String]) -> Vec<(usize, f32)> {
    let n = idx.chunks.len() as f32;
    let (k1, b) = (1.4f32, 0.75f32);
    let mut scores: Vec<(usize, f32)> = vec![];
    for (i, tf) in idx.tf.iter().enumerate() {
        let mut s = 0.0;
        for t in q {
            if let Some(f) = tf.get(t) {
                let df = *idx.df.get(t).unwrap_or(&1) as f32;
                let idf = ((n - df + 0.5) / (df + 0.5) + 1.0).ln();
                let f = *f as f32;
                s += idf * f * (k1 + 1.0) / (f + k1 * (1.0 - b + b * idx.len[i] as f32 / idx.avgdl));
            }
        }
        if s > 0.0 {
            scores.push((i, s));
        }
    }
    scores.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap());
    scores
}

/// Busca nos notebooks. Usa embeddings se todos os trechos tiverem vetores do modelo configurado.
pub async fn search(
    cfg: &Config,
    router: Option<&crate::llm::Router>,
    ids: &[String],
    query: &str,
    k: usize,
) -> Result<Vec<Hit>> {
    let idx = load_index(ids)?;
    if idx.chunks.is_empty() {
        return Ok(vec![]);
    }
    let q = tokens(query);
    let lex = bm25(&idx, &q);
    let mut fused: HashMap<usize, f32> = HashMap::new();
    for (r, (i, _)) in lex.iter().take(60).enumerate() {
        *fused.entry(*i).or_default() += 1.0 / (60.0 + r as f32);
    }
    // vetores
    let have_emb = idx.emb.iter().any(|e| e.is_some());
    if have_emb {
        if let (Some(router), Some(model)) = (router, cfg.roles.embedding.as_ref()) {
            if idx.emb_model.as_deref() == Some(model.as_str()) {
                if let Ok(mut qv) = embed(cfg, router, &[format!("{}{query}", query_prefix(model))]).await {
                    let qv = qv.remove(0);
                    let mut sem: Vec<(usize, f32)> = idx
                        .emb
                        .iter()
                        .enumerate()
                        .filter_map(|(i, e)| e.as_ref().map(|v| (i, dot(v, &qv))))
                        .collect();
                    sem.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap());
                    for (r, (i, _)) in sem.iter().take(60).enumerate() {
                        *fused.entry(*i).or_default() += 1.0 / (60.0 + r as f32);
                    }
                }
            }
        }
    }
    let mut v: Vec<(usize, f32)> = fused.into_iter().collect();
    v.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap());
    // sem nenhuma palavra em comum e sem vetores: devolve o começo das fontes (perguntas gerais)
    if v.is_empty() {
        v = (0..idx.chunks.len().min(k)).map(|i| (i, 0.0)).collect();
    }
    Ok(v.into_iter()
        .take(k)
        .map(|(i, s)| {
            let (nb, name, c) = &idx.chunks[i];
            Hit {
                notebook: nb.clone(),
                source_id: c.source.clone(),
                source: name.clone(),
                idx: c.idx,
                page: c.page,
                heading: c.heading.clone(),
                text: c.text.clone(),
                score: s,
            }
        })
        .collect())
}

/// Lê trechos seguidos de uma fonte (para o modelo ler o documento por partes).
pub fn read(ids: &[String], source: &str, from: usize, count: usize) -> Result<String> {
    let k = fold(source);
    for id in ids {
        let m = find(id)?;
        if let Some(s) = m
            .sources
            .iter()
            .find(|s| s.id == source || fold(&s.name) == k)
            .or_else(|| m.sources.iter().find(|s| fold(&s.name).contains(&k)))
        {
            let cs = load_chunks(&m.id, &s.id)?;
            if cs.is_empty() {
                return Ok(format!("{} não tem texto extraído", s.name));
            }
            let from = from.min(cs.len() - 1);
            let mut out = format!(
                "{} — trechos {}-{} de {}\n",
                s.name,
                from + 1,
                (from + count).min(cs.len()),
                cs.len()
            );
            for c in cs.iter().skip(from).take(count) {
                out.push_str(&format!(
                    "\n--- trecho {}{} ---\n{}\n",
                    c.idx + 1,
                    c.page.map(|p| format!(" (p. {p})")).unwrap_or_default(),
                    c.text
                ));
            }
            return Ok(out);
        }
    }
    bail!("fonte '{source}' não encontrada nos notebooks anexados")
}

/// Lista curta das fontes, para as instruções do agente.
pub fn overview(ids: &[String]) -> String {
    let mut out = String::new();
    for id in ids {
        if let Ok(m) = find(id) {
            out.push_str(&format!("- Notebook \"{}\":\n", m.name));
            let on: Vec<&Source> = m.sources.iter().filter(|s| s.enabled).collect();
            for s in on.iter().take(40) {
                out.push_str(&format!(
                    "  - {} ({}, {}{} trechos)\n",
                    s.name,
                    s.kind,
                    if s.pages > 0 { format!("{} p., ", s.pages) } else { String::new() },
                    s.chunks
                ));
            }
            if on.len() > 40 {
                out.push_str(&format!("  - … e mais {} fontes\n", on.len() - 40));
            }
        }
    }
    out
}

/// Monta o bloco de trechos para a pergunta, dentro do orçamento de tokens.
pub async fn context_block(
    cfg: &Config,
    router: Option<&crate::llm::Router>,
    ids: &[String],
    question: &str,
    budget_tokens: usize,
    chars_per_token: f64,
) -> Option<String> {
    if ids.is_empty() || budget_tokens < 300 {
        return None;
    }
    let hits = search(cfg, router, ids, question, 40).await.ok()?;
    if hits.is_empty() {
        return None;
    }
    let max_chars = (budget_tokens as f64 * chars_per_token) as usize;
    let names: Vec<String> = ids.iter().filter_map(|i| find(i).ok().map(|m| m.name)).collect();
    let mut out = format!(
        "<fontes_notebook>\nTrechos recuperados automaticamente dos notebooks anexados ({}). \
         Responda com base neles e cite as fontes como [1], [2]. Se não bastarem, use notebook_search \
         (outras palavras) ou notebook_read (ler a fonte por partes). Se a resposta não estiver nas fontes, diga isso.\n",
        names.join(", ")
    );
    let mut n = 0;
    for h in hits {
        let block = format!("\n[{}] {}\n{}\n", n + 1, h.label(), h.text);
        if out.len() + block.len() > max_chars && n > 0 {
            break;
        }
        out.push_str(&block);
        n += 1;
    }
    out.push_str("</fontes_notebook>\n\n");
    Some(out)
}

/// Remove os blocos de trechos de mensagens antigas (o modelo pode buscar de novo se precisar).
pub fn strip_block(s: &str) -> Option<String> {
    let a = s.find("<fontes_notebook>")?;
    let b = s.find("</fontes_notebook>")? + "</fontes_notebook>".len();
    Some(format!(
        "{}[trechos do notebook usados nesta pergunta foram omitidos]\n{}",
        &s[..a],
        s[b..].trim_start()
    ))
}

// ---------------------------------------------------------------- embeddings

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

fn normalize(v: &mut [f32]) {
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if n > 0.0 {
        v.iter_mut().for_each(|x| *x /= n);
    }
}

/// Prefixos que alguns modelos de embedding esperam.
fn query_prefix(model: &str) -> &'static str {
    let m = model.to_lowercase();
    if m.contains("nomic") {
        "search_query: "
    } else if m.contains("e5") {
        "query: "
    } else {
        ""
    }
}
fn doc_prefix(model: &str) -> &'static str {
    let m = model.to_lowercase();
    if m.contains("nomic") {
        "search_document: "
    } else if m.contains("e5") {
        "passage: "
    } else {
        ""
    }
}

pub async fn embed(cfg: &Config, router: &crate::llm::Router, texts: &[String]) -> Result<Vec<Vec<f32>>> {
    let spec = cfg
        .roles
        .embedding
        .clone()
        .ok_or_else(|| anyhow!("nenhum modelo de embedding definido (iam models role embedding <modelo>)"))?;
    let (ep, model) = router.resolve(&spec).await?;
    let mut req = reqwest::Client::new()
        .post(format!("{}/embeddings", ep.base_url.trim_end_matches('/')))
        .json(&serde_json::json!({"model": model, "input": texts}))
        .timeout(std::time::Duration::from_secs(300));
    if let Some(k) = &ep.api_key {
        req = req.bearer_auth(k);
    }
    let r = req.send().await?;
    if !r.status().is_success() {
        let st = r.status();
        bail!("embeddings: HTTP {st}: {}", crate::types::truncate(&r.text().await.unwrap_or_default(), 300));
    }
    let v: serde_json::Value = r.json().await?;
    let mut out = vec![];
    for d in v["data"].as_array().cloned().unwrap_or_default() {
        let mut e: Vec<f32> = d["embedding"]
            .as_array()
            .map(|a| a.iter().filter_map(|x| x.as_f64()).map(|x| x as f32).collect())
            .unwrap_or_default();
        normalize(&mut e);
        out.push(e);
    }
    if out.len() != texts.len() {
        bail!("embeddings: o servidor devolveu {} vetores para {} textos", out.len(), texts.len());
    }
    Ok(out)
}

fn read_vectors(p: &Path, dim: usize) -> Result<Vec<Vec<f32>>> {
    let b = std::fs::read(p)?;
    let f: Vec<f32> = b
        .chunks_exact(4)
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect();
    Ok(f.chunks(dim).map(|c| c.to_vec()).collect())
}

/// Calcula os vetores das fontes que ainda não têm (ou que foram feitos com outro modelo).
/// `progress(feitos, total)` é chamado a cada lote.
pub async fn embed_pending(
    cfg: &Config,
    router: &crate::llm::Router,
    key: &str,
    progress: impl Fn(usize, usize),
) -> Result<usize> {
    let Some(model) = cfg.roles.embedding.clone() else {
        return Ok(0);
    };
    let m = find(key)?;
    let todo: Vec<Source> = m
        .sources
        .iter()
        .filter(|s| s.chunks > 0 && (s.dim == 0 || s.embed_model.as_deref() != Some(model.as_str())))
        .cloned()
        .collect();
    let total: usize = todo.iter().map(|s| s.chunks).sum();
    let mut done = 0;
    for s in todo {
        let cs = load_chunks(&m.id, &s.id)?;
        let mut bytes: Vec<u8> = Vec::with_capacity(cs.len() * 4 * 768);
        let mut dim = 0;
        for batch in cs.chunks(16) {
            let texts: Vec<String> = batch
                .iter()
                .map(|c| {
                    format!(
                        "{}{}{}\n{}",
                        doc_prefix(&model),
                        s.name,
                        c.heading.as_ref().map(|h| format!(" — {h}")).unwrap_or_default(),
                        crate::types::truncate(&c.text, 2400)
                    )
                })
                .collect();
            let vs = embed(cfg, router, &texts).await?;
            for v in vs {
                dim = v.len();
                for x in v {
                    bytes.extend_from_slice(&x.to_le_bytes());
                }
            }
            done += batch.len();
            progress(done, total);
        }
        std::fs::write(root().join(&m.id).join("emb").join(format!("{}.f32", s.id)), &bytes)?;
        let mut m2 = find(&m.id)?;
        if let Some(x) = m2.sources.iter_mut().find(|x| x.id == s.id) {
            x.dim = dim;
            x.embed_model = Some(model.clone());
        }
        save_meta(&mut m2)?;
    }
    Ok(done)
}

#[cfg(test)]
mod t {
    use super::*;

    #[test]
    fn tokens_sem_acento_e_plural() {
        assert_eq!(tokens("As Notas Fiscais da Ação"), vec!["nota", "fiscai", "acao"]);
    }

    #[test]
    fn chunk_respeita_tamanho_e_pagina() {
        let p1 = "Primeiro parágrafo.\n\n".repeat(200);
        let parts = vec![(Some(1), None, p1), (Some(2), None, "# Capítulo 2\nTexto da página dois.".into())];
        let cs = chunk("s1", &parts);
        assert!(cs.len() > 2);
        assert!(cs.iter().all(|c| c.text.len() <= CHUNK_CHARS + 200));
        let last = cs.last().unwrap();
        assert_eq!(last.page, Some(2));
        assert_eq!(last.heading.as_deref(), Some("Capítulo 2"));
        assert!(cs.iter().enumerate().all(|(i, c)| c.idx == i));
    }

    #[test]
    fn docx_xml() {
        let xml = r#"<w:body><w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Título</w:t></w:r></w:p><w:p><w:r><w:t xml:space="preserve">Olá </w:t></w:r><w:r><w:t>mundo &amp; cia</w:t></w:r></w:p></w:body>"#;
        let t = ooxml_text(xml, "w:p", "w:t");
        assert!(t.contains("# Título"));
        assert!(t.contains("Olá mundo & cia"));
    }

    #[test]
    fn remove_bloco() {
        let s = "<fontes_notebook>\n[1] x\n</fontes_notebook>\n\nqual o prazo?";
        let r = strip_block(s).unwrap();
        assert!(r.contains("omitidos") && r.ends_with("qual o prazo?") && !r.contains("[1] x"));
    }
}
