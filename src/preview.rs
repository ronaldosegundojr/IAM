//! Prévia de documentos: pptx/docx/xlsx/odt… → PDF (LibreOffice) → imagens por página
//! (PDFium, pdftoppm, mutool ou PyMuPDF). Usada pelo painel lateral da interface e pela
//! revisão visual do agente (preview_document).

use crate::config::{iam_home, Config};
use anyhow::{anyhow, bail, Context, Result};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const DOC_EXTS: &[&str] = &["pptx", "ppt", "odp", "docx", "doc", "odt", "rtf", "xlsx", "xls", "ods", "csv", "pdf", "txt", "md"];

pub struct Rendered {
    pub pdf: PathBuf,
    pub pages: Vec<PathBuf>,
    pub engine: &'static str,
    pub dir: PathBuf,
}

fn cache_dir(input: &Path) -> Result<PathBuf> {
    let canon = std::fs::canonicalize(input).with_context(|| format!("arquivo não encontrado: {}", input.display()))?;
    let md = std::fs::metadata(&canon)?;
    let mut h = Sha256::new();
    h.update(canon.to_string_lossy().as_bytes());
    h.update(md.len().to_le_bytes());
    if let Ok(t) = md.modified() {
        h.update(format!("{t:?}").as_bytes());
    }
    let id = format!("{:x}", h.finalize());
    Ok(iam_home().join("cache").join("preview").join(&id[..16]))
}

/// Converte para PDF com o LibreOffice (perfil próprio, para não brigar com um LibreOffice aberto).
pub async fn to_pdf(input: &Path, dir: &Path) -> Result<PathBuf> {
    let ext = input.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if ext == "pdf" {
        return Ok(input.to_path_buf());
    }
    let out = dir.join("doc.pdf");
    if out.exists() {
        return Ok(out);
    }
    let so = crate::deps::soffice().ok_or_else(|| anyhow!(crate::deps::missing_msg("libreoffice")))?;
    std::fs::create_dir_all(dir)?;
    let profile = iam_home().join("cache").join("lo-profile");
    ensure_recalc_profile(&profile);
    let url = format!("file:///{}", profile.to_string_lossy().replace('\\', "/").trim_start_matches('/'));
    // copia com nome simples: o LibreOffice usa o nome do arquivo para o PDF
    let tmp_in = dir.join(format!("doc.{ext}"));
    std::fs::copy(input, &tmp_in)?;
    let mut c = tokio::process::Command::new(so);
    c.arg(format!("-env:UserInstallation={url}"))
        .args(["--headless", "--norestore", "--nolockcheck", "--nodefault", "--convert-to", "pdf", "--outdir"])
        .arg(dir)
        .arg(&tmp_in)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    {
        c.creation_flags(0x08000000);
    }
    let o = tokio::time::timeout(Duration::from_secs(240), c.output())
        .await
        .map_err(|_| anyhow!("o LibreOffice passou de 4 minutos convertendo {}", input.display()))??;
    let _ = std::fs::remove_file(&tmp_in);
    if !out.exists() {
        bail!(
            "o LibreOffice não gerou o PDF ({}). Feche janelas do LibreOffice abertas e tente de novo.",
            String::from_utf8_lossy(&o.stderr).trim()
        );
    }
    Ok(out)
}

fn pymupdf_render(pdf: &Path, dir: &Path, width: u32) -> Result<Vec<PathBuf>> {
    let py = crate::deps::python().ok_or_else(|| anyhow!("sem python"))?;
    let code = format!(
        "import fitz,sys\nd=fitz.open(sys.argv[1])\nfor i,p in enumerate(d):\n  z={width}/p.rect.width\n  p.get_pixmap(matrix=fitz.Matrix(z,z)).save(sys.argv[2]+'/p%04d.png'%(i+1))\nprint(len(d))"
    );
    let o = std::process::Command::new(py).args(["-c", &code]).arg(pdf).arg(dir).output()?;
    if !o.status.success() {
        bail!("PyMuPDF: {}", String::from_utf8_lossy(&o.stderr));
    }
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.file_name().map(|n| n.to_string_lossy().starts_with('p') && n.to_string_lossy().ends_with(".png")).unwrap_or(false))
        .collect();
    v.sort();
    Ok(v)
}

/// PDF → imagens (uma por página), com cache por arquivo + data de modificação.
pub async fn render(cfg: &Config, input: &Path, width: u32) -> Result<Rendered> {
    let dir = cache_dir(input)?;
    std::fs::create_dir_all(&dir)?;
    let marker = dir.join("pages.json");
    if let Ok(s) = std::fs::read_to_string(&marker) {
        if let Ok(v) = serde_json::from_str::<Vec<PathBuf>>(&s) {
            if !v.is_empty() && v.iter().all(|p| p.exists()) {
                let pdf = if input.extension().map(|e| e == "pdf").unwrap_or(false) { input.to_path_buf() } else { dir.join("doc.pdf") };
                return Ok(Rendered { pdf, pages: v, engine: "cache", dir });
            }
        }
    }
    let pdf = to_pdf(input, &dir).await?;
    let n = lopdf::Document::load(&pdf).map(|d| d.get_pages().len()).unwrap_or(0).max(1);
    let n = n.min(60);
    let cfg2 = cfg.clone();
    let (pdf2, dir2) = (pdf.clone(), dir.clone());
    let res = tokio::task::spawn_blocking(move || crate::ocr::render_pages(&cfg2, &pdf2, &(1..=n).collect::<Vec<_>>(), width, &dir2)).await?;
    let (pages, engine) = match res {
        Ok((v, e)) if !v.is_empty() => (v.into_iter().map(|(_, p)| p).collect::<Vec<_>>(), e),
        _ => match pymupdf_render(&pdf, &dir, width) {
            Ok(v) if !v.is_empty() => (v, "PyMuPDF"),
            _ => bail!(crate::deps::missing_msg("pdfium")),
        },
    };
    let _ = std::fs::write(&marker, serde_json::to_string(&pages)?);
    Ok(Rendered { pdf, pages, engine, dir })
}

/// Junta páginas numa grade (2 colunas) para a revisão visual ver várias de uma vez.
pub fn grids(pages: &[PathBuf], dir: &Path, per: usize, tile_w: u32) -> Result<Vec<PathBuf>> {
    use image::{imageops, RgbImage};
    let mut out = vec![];
    for (g, chunk) in pages.chunks(per.max(1)).enumerate() {
        let tiles: Vec<RgbImage> = chunk
            .iter()
            .filter_map(|p| image::open(p).ok())
            .map(|im| {
                let h = (im.height() as f32 * tile_w as f32 / im.width().max(1) as f32) as u32;
                imageops::resize(&im.to_rgb8(), tile_w, h.max(1), imageops::FilterType::Triangle)
            })
            .collect();
        if tiles.is_empty() {
            continue;
        }
        let cols = 2u32.min(tiles.len() as u32);
        let th = tiles.iter().map(|t| t.height()).max().unwrap_or(1);
        let rows = (tiles.len() as u32).div_ceil(cols);
        let gap = 12;
        let mut canvas = RgbImage::from_pixel(cols * tile_w + (cols + 1) * gap, rows * th + (rows + 1) * gap, image::Rgb([150, 150, 150]));
        for (i, t) in tiles.iter().enumerate() {
            let (c, r) = (i as u32 % cols, i as u32 / cols);
            imageops::overlay(&mut canvas, t, (gap + c * (tile_w + gap)) as i64, (gap + r * (th + gap)) as i64);
        }
        let f = dir.join(format!("grade-{}.png", g + 1));
        canvas.save(&f)?;
        out.push(f);
    }
    Ok(out)
}

/// Erros de fórmula visíveis numa planilha convertida (#REF!, #DIV/0!…).
pub fn formula_errors(pdf: &Path) -> Vec<String> {
    let Ok(bytes) = std::fs::read(pdf) else { return vec![] };
    let Ok(Ok(text)) = std::panic::catch_unwind(|| pdf_extract::extract_text_from_mem(&bytes)) else { return vec![] };
    ["#REF!", "#DIV/0!", "#NAME?", "#VALUE!", "#N/A", "#NUM!", "Err:5", "Err:502", "#NOME?", "#VALOR!"]
        .iter()
        .filter_map(|e| {
            let n = text.matches(e).count();
            (n > 0).then(|| format!("{e} ×{n}"))
        })
        .collect()
}

pub const REVIEW_PROMPT: &str = "Você revisa a aparência de slides/páginas antes de entregar ao cliente. As imagens estão em ordem (esquerda→direita, cima→baixo), começando na página {first}. \
Liste APENAS problemas visíveis, um por linha, no formato 'Página N: problema → como corrigir'. Procure: texto cortado ou saindo da caixa/do slide; elementos sobrepostos ou encostados; \
texto pequeno demais; baixo contraste; títulos em alturas diferentes; colunas/cartões desalinhados ou com tamanhos desiguais sem motivo; espaço vazio grande ou área apertada; \
gráfico sem rótulos ou ilegível; números em formato errado para o Brasil (1,234.5 em vez de 1.234,5); acentos corrompidos (Ã§, â€); texto de exemplo esquecido (lorem, xxx, TODO). \
Se não houver problemas, responda só: Sem problemas visíveis.";

/// Perfil do LibreOffice da prévia: recalcula todas as fórmulas ao abrir xlsx/ods (sem isso,
/// fórmulas gravadas sem valor em cache aparecem como 0 e erros como #REF! ficam escondidos).
fn ensure_recalc_profile(profile: &Path) {
    let user = profile.join("user");
    let f = user.join("registrymodifications.xcu");
    if f.exists() {
        if let Ok(s) = std::fs::read_to_string(&f) {
            if s.contains("OOXMLRecalcMode") {
                return;
            }
        }
    }
    let _ = std::fs::create_dir_all(&user);
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<oor:items xmlns:oor="http://openoffice.org/2001/registry" xmlns:xs="http://www.w3.org/2001/XMLSchema" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
<item oor:path="/org.openoffice.Office.Calc/Formula/Load"><prop oor:name="OOXMLRecalcMode" oor:op="fuse"><value>0</value></prop></item>
<item oor:path="/org.openoffice.Office.Calc/Formula/Load"><prop oor:name="ODFRecalcMode" oor:op="fuse"><value>0</value></prop></item>
</oor:items>
"#;
    let _ = std::fs::write(&f, xml);
}
