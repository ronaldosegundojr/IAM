//! OCR de PDFs escaneados (e de páginas sem texto em PDFs mistos).
//!
//! 1. Renderiza as páginas em PNG: PDFium (baixado com `iam ocr install`, o mesmo motor do Chrome),
//!    `pdftoppm` (poppler) ou `mutool` (MuPDF) se instalados; por último, extrai as imagens que o
//!    próprio PDF guarda (JPEG, ou cinza/RGB/1 bit sem compressão especial).
//! 2. Lê o texto: Tesseract (rápido, offline; páginas em paralelo) ou o modelo de visão do IAM
//!    (melhor em tabelas, formulários e letra difícil, porém mais lento).

use crate::config::Config;
use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OcrCfg {
    /// auto (Tesseract se instalado, senão o modelo de visão) | tesseract | vision | off
    #[serde(default = "auto")]
    pub engine: String,
    /// idiomas do Tesseract, ex.: "por+eng" (só os instalados são usados)
    #[serde(default = "langs")]
    pub languages: String,
    /// resolução da renderização para o Tesseract (o modelo de visão usa ~1500 px de largura)
    #[serde(default = "dpi")]
    pub dpi: u32,
    /// caminho do tesseract(.exe), se não estiver no PATH
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tesseract: Option<String>,
    /// pasta com pdfium.dll / libpdfium.so (padrão: ~/.iam/bin)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pdfium: Option<String>,
    /// páginas com menos caracteres que isso são tratadas como imagem
    #[serde(default = "min_chars")]
    pub min_chars: usize,
}
fn auto() -> String {
    "auto".into()
}
fn langs() -> String {
    "por+eng".into()
}
fn dpi() -> u32 {
    300
}
fn min_chars() -> usize {
    40
}
impl Default for OcrCfg {
    fn default() -> Self {
        Self {
            engine: auto(),
            languages: langs(),
            dpi: dpi(),
            tesseract: None,
            pdfium: None,
            min_chars: min_chars(),
        }
    }
}

// ---------------------------------------------------------------- PDFium

struct Pdfium(pdfium_render::prelude::Pdfium);
// thread_safe: o pdfium-render serializa as chamadas internamente
unsafe impl Send for Pdfium {}
unsafe impl Sync for Pdfium {}

fn pdfium_dirs(cfg: &Config) -> Vec<PathBuf> {
    let mut v = vec![];
    if let Some(p) = &cfg.ocr.pdfium {
        v.push(PathBuf::from(p));
    }
    v.push(crate::config::iam_home().join("bin"));
    if let Ok(exe) = std::env::current_exe() {
        if let Some(d) = exe.parent() {
            v.push(d.to_path_buf());
        }
    }
    v
}

pub fn pdfium_available(cfg: &Config) -> bool {
    pdfium(cfg).is_some()
}

fn pdfium(cfg: &Config) -> Option<&'static Mutex<Pdfium>> {
    static P: OnceLock<Option<Mutex<Pdfium>>> = OnceLock::new();
    P.get_or_init(|| {
        use pdfium_render::prelude::Pdfium as P;
        for d in pdfium_dirs(cfg) {
            let lib = P::pdfium_platform_library_name_at_path(&d);
            if lib.exists() {
                if let Ok(b) = P::bind_to_library(&lib) {
                    return Some(Mutex::new(Pdfium(P::new(b))));
                }
            }
        }
        P::bind_to_system_library()
            .ok()
            .map(|b| Mutex::new(Pdfium(P::new(b))))
    })
    .as_ref()
}

/// Texto por página via PDFium (extração mais robusta que a embutida). None se o PDFium não estiver disponível.
pub fn pdfium_text(cfg: &Config, bytes: &[u8]) -> Option<Vec<String>> {
    let g = pdfium(cfg)?.lock().ok()?;
    let doc = g.0.load_pdf_from_byte_slice(bytes, None).ok()?;
    let mut out = vec![];
    for page in doc.pages().iter() {
        out.push(page.text().map(|t| t.all()).unwrap_or_default());
    }
    Some(out)
}

pub fn page_count(cfg: &Config, bytes: &[u8]) -> usize {
    if let Some(p) = pdfium(cfg) {
        if let Ok(g) = p.lock() {
            if let Ok(d) = g.0.load_pdf_from_byte_slice(bytes, None) {
                return d.pages().len() as usize;
            }
        }
    }
    lopdf::Document::load_mem(bytes)
        .map(|d| d.get_pages().len())
        .unwrap_or(0)
}

// ---------------------------------------------------------------- renderização

/// Renderiza as páginas pedidas (1 = primeira) como PNG em `dir`. `width` = largura alvo em pixels
/// (0 = usar o dpi do config). Devolve (página, arquivo) e o nome do renderizador usado.
/// Lado maior das páginas renderizadas para o OCR (≈ 250 dpi em A4).
const MAX_SIDE: u32 = 3000;

pub fn render_pages(
    cfg: &Config,
    pdf: &Path,
    pages: &[usize],
    width: u32,
    dir: &Path,
) -> Result<(Vec<(usize, PathBuf)>, &'static str)> {
    std::fs::create_dir_all(dir)?;
    let bytes = std::fs::read(pdf)?;
    // PDFium
    if let Some(p) = pdfium(cfg) {
        use pdfium_render::prelude::*;
        let g = p.lock().map_err(|_| anyhow!("PDFium ocupado"))?;
        let doc = g
            .0
            .load_pdf_from_byte_slice(&bytes, None)
            .map_err(|e| anyhow!("PDFium não abriu o PDF: {e:?}"))?;
        let mut out = vec![];
        for &n in pages {
            let Ok(page) = doc.pages().get((n - 1) as i32) else { continue };
            let (pw, ph) = (page.width().value, page.height().value);
            let mut w = if width > 0 {
                width as f32
            } else {
                pw / 72.0 * cfg.ocr.dpi as f32
            };
            // páginas grandes a 300 dpi viram imagens enormes (mais lentas e sem ganho de leitura):
            // limita o lado maior a MAX_SIDE
            let long = w * (ph / pw).max(1.0);
            if long > MAX_SIDE as f32 {
                w *= MAX_SIDE as f32 / long;
            }
            let cfgr = PdfRenderConfig::new().set_target_width((w as i32).clamp(400, 5000));
            let bmp = page
                .render_with_config(&cfgr)
                .map_err(|e| anyhow!("PDFium: falha ao renderizar a página {n}: {e:?}"))?;
            let img = bmp
                .as_image()
                .map_err(|e| anyhow!("PDFium: imagem da página {n}: {e:?}"))?;
            let f = dir.join(format!("p{n:04}.png"));
            img.to_rgb8().save(&f)?;
            out.push((n, f));
        }
        return Ok((out, "PDFium"));
    }
    let dpi = if width > 0 { 150 } else { cfg.ocr.dpi };
    // poppler
    if which::which("pdftoppm").is_ok() {
        let mut out = vec![];
        for &n in pages {
            let base = dir.join(format!("p{n:04}"));
            let st = std::process::Command::new("pdftoppm")
                .args(["-r", &dpi.to_string(), "-scale-to", &MAX_SIDE.to_string(), "-png", "-singlefile", "-f", &n.to_string(), "-l", &n.to_string()])
                .arg(pdf)
                .arg(&base)
                .status()?;
            let f = base.with_extension("png");
            if st.success() && f.exists() {
                out.push((n, f));
            }
        }
        return Ok((out, "pdftoppm"));
    }
    // MuPDF
    if which::which("mutool").is_ok() {
        let mut out = vec![];
        for &n in pages {
            let f = dir.join(format!("p{n:04}.png"));
            let st = std::process::Command::new("mutool")
                .args(["draw", "-r", &dpi.to_string(), "-o"])
                .arg(&f)
                .arg(pdf)
                .arg(n.to_string())
                .status()?;
            if st.success() && f.exists() {
                out.push((n, f));
            }
        }
        return Ok((out, "mutool"));
    }
    // imagens guardadas no próprio PDF (a maioria dos escaneamentos tem uma por página)
    let out = embedded_images(&bytes, pages, dir)?;
    if out.is_empty() {
        bail!("não consegui transformar as páginas em imagem. Rode `iam ocr install` (baixa o PDFium)");
    }
    Ok((out, "imagens do PDF"))
}

/// Maior imagem de cada página, gravada como arquivo. JPEG vai direto; cinza/RGB/1 bit viram PNG.
fn embedded_images(bytes: &[u8], pages: &[usize], dir: &Path) -> Result<Vec<(usize, PathBuf)>> {
    let doc = lopdf::Document::load_mem(bytes).context("PDF inválido")?;
    let map = doc.get_pages();
    let mut out = vec![];
    for &n in pages {
        let Some(id) = map.get(&(n as u32)) else { continue };
        let Ok(imgs) = doc.get_page_images(*id) else { continue };
        let Some(img) = imgs.iter().max_by_key(|i| i.width * i.height) else { continue };
        let mut filters = img.filters.clone().unwrap_or_default();
        // camadas de texto (ASCII85/ASCIIHex) antes da compressão de verdade
        let mut data = img.content.to_vec();
        while let Some(f0) = filters.first().cloned() {
            match f0.as_str() {
                "ASCII85Decode" | "A85" => data = ascii85(&data),
                "ASCIIHexDecode" | "AHx" => data = asciihex(&data),
                _ => break,
            }
            filters.remove(0);
        }
        if filters.first().map(|f| f == "DCTDecode" || f == "DCT").unwrap_or(false) {
            let f = dir.join(format!("p{n:04}.jpg"));
            std::fs::write(&f, &data)?;
            out.push((n, f));
            continue;
        }
        let raw = match filters.first().map(String::as_str) {
            None => data,
            Some("FlateDecode") | Some("Fl") if filters.len() == 1 => {
                let mut d = flate_decode(&data);
                if d.is_empty() {
                    continue;
                }
                std::mem::swap(&mut d, &mut data);
                data
            }
            _ => continue, // JBIG2, CCITT, JPX: precisa do PDFium
        };
        let (w, h) = (img.width as u32, img.height as u32);
        let bpc = img.bits_per_component.unwrap_or(8);
        let cs = img.color_space.clone().unwrap_or_default();
        let f = dir.join(format!("p{n:04}.png"));
        let ok = match (cs.as_str(), bpc) {
            ("DeviceGray", 8) => image::GrayImage::from_raw(w, h, raw).map(|i| i.save(&f).is_ok()),
            ("DeviceRGB", 8) => image::RgbImage::from_raw(w, h, raw).map(|i| i.save(&f).is_ok()),
            (_, 1) => {
                let row = w.div_ceil(8) as usize;
                let mut px = Vec::with_capacity((w * h) as usize);
                for y in 0..h as usize {
                    for x in 0..w as usize {
                        let b = raw.get(y * row + x / 8).copied().unwrap_or(0);
                        px.push(if b & (0x80 >> (x % 8)) != 0 { 255 } else { 0 });
                    }
                }
                image::GrayImage::from_raw(w, h, px).map(|i| i.save(&f).is_ok())
            }
            _ => None,
        };
        if ok == Some(true) {
            out.push((n, f));
        }
    }
    Ok(out)
}

fn ascii85(input: &[u8]) -> Vec<u8> {
    let mut out = vec![];
    let mut grp: Vec<u32> = vec![];
    let body: Vec<u8> = input
        .iter()
        .copied()
        .filter(|c| !c.is_ascii_whitespace())
        .collect();
    let body = body.strip_prefix(b"<~").unwrap_or(&body);
    for &c in body {
        if c == b'~' {
            break;
        }
        if c == b'z' && grp.is_empty() {
            out.extend_from_slice(&[0, 0, 0, 0]);
            continue;
        }
        if !(b'!'..=b'u').contains(&c) {
            continue;
        }
        grp.push((c - b'!') as u32);
        if grp.len() == 5 {
            let v = grp.iter().fold(0u32, |a, d| a.wrapping_mul(85).wrapping_add(*d));
            out.extend_from_slice(&v.to_be_bytes());
            grp.clear();
        }
    }
    if !grp.is_empty() {
        let n = grp.len();
        while grp.len() < 5 {
            grp.push(84);
        }
        let v = grp.iter().fold(0u32, |a, d| a.wrapping_mul(85).wrapping_add(*d));
        out.extend_from_slice(&v.to_be_bytes()[..n - 1]);
    }
    out
}

fn asciihex(input: &[u8]) -> Vec<u8> {
    let hex: Vec<u8> = input
        .iter()
        .copied()
        .take_while(|c| *c != b'>')
        .filter(|c| c.is_ascii_hexdigit())
        .collect();
    hex.chunks(2)
        .filter_map(|p| {
            let s = std::str::from_utf8(p).ok()?;
            u8::from_str_radix(&format!("{s:0<2}"), 16).ok()
        })
        .collect()
}

fn flate_decode(data: &[u8]) -> Vec<u8> {
    use std::io::Read;
    let mut out = vec![];
    let mut z = flate2::read::ZlibDecoder::new(data);
    if z.read_to_end(&mut out).is_err() {
        out.clear();
    }
    out
}

// ---------------------------------------------------------------- Tesseract

pub fn tesseract(cfg: &Config) -> Option<PathBuf> {
    if let Some(p) = &cfg.ocr.tesseract {
        let p = PathBuf::from(p);
        if p.exists() {
            return Some(p);
        }
    }
    if let Ok(p) = which::which("tesseract") {
        return Some(p);
    }
    if cfg!(windows) {
        for base in [
            std::env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".into()),
            std::env::var("ProgramFiles(x86)").unwrap_or_default(),
            std::env::var("LOCALAPPDATA").map(|l| format!(r"{l}\Programs")).unwrap_or_default(),
        ] {
            let p = PathBuf::from(base).join("Tesseract-OCR").join("tesseract.exe");
            if p.exists() {
                return Some(p);
            }
        }
    }
    None
}

/// Idiomas pedidos que estão instalados (o Tesseract falha se pedir um que não existe).
fn tess_langs(exe: &Path, wanted: &str) -> String {
    let out = std::process::Command::new(exe)
        .arg("--list-langs")
        .output()
        .map(|o| format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)))
        .unwrap_or_default();
    let have: Vec<&str> = out.lines().map(str::trim).collect();
    let ok: Vec<&str> = wanted.split('+').filter(|l| have.contains(l)).collect();
    if ok.is_empty() {
        "eng".into()
    } else {
        ok.join("+")
    }
}

fn tesseract_page(exe: &Path, img: &Path, langs: &str, single_thread: bool) -> Result<String> {
    let mut c = std::process::Command::new(exe);
    c.arg(img).arg("stdout").args(["-l", langs, "--psm", "3"]);
    // com várias páginas em paralelo, cada tesseract usa uma thread (mais rápido no total)
    if single_thread {
        c.env("OMP_THREAD_LIMIT", "1");
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x08000000);
    }
    let o = c.output().context("falha ao rodar o tesseract")?;
    if !o.status.success() {
        bail!("tesseract: {}", String::from_utf8_lossy(&o.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&o.stdout).to_string())
}

// ---------------------------------------------------------------- OCR

pub struct OcrResult {
    pub pages: Vec<(usize, String)>,
    pub engine: String,
    pub renderer: String,
    pub failed: Vec<usize>,
}

const VISION_PROMPT: &str = "Transcreva fielmente TODO o texto desta página digitalizada, na ordem de leitura. \
Mantenha títulos, parágrafos e listas; tabelas em Markdown. Não resuma, não traduza e não comente. \
Se a página não tiver texto, responda apenas: [sem texto]";

/// Motor que será usado, ou o motivo de não haver nenhum.
pub fn engine(cfg: &Config, has_ctx: bool) -> std::result::Result<&'static str, String> {
    let vision_ok = has_ctx && cfg.roles.vision_enabled;
    match cfg.ocr.engine.as_str() {
        "off" => Err("OCR desligado (ocr.engine = \"off\")".into()),
        "tesseract" => tesseract(cfg).map(|_| "tesseract").ok_or_else(|| "Tesseract não instalado".into()),
        "vision" | "visao" => {
            if vision_ok {
                Ok("visão")
            } else {
                Err("modelo de visão desligado".into())
            }
        }
        _ => {
            if tesseract(cfg).is_some() {
                Ok("tesseract")
            } else if vision_ok {
                Ok("visão")
            } else {
                Err("sem motor de OCR: instale o Tesseract (winget install UB-Mannheim.TesseractOCR) ou ligue a visão".into())
            }
        }
    }
}

/// Faz OCR das páginas indicadas. `progress(feitas, total)`.
pub async fn ocr_pdf(
    cfg: &Config,
    ctx: Option<&crate::tools::ToolCtx>,
    pdf: &Path,
    pages: &[usize],
    progress: &(dyn Fn(usize, usize) + Send + Sync),
) -> Result<OcrResult> {
    let eng = engine(cfg, ctx.is_some()).map_err(|e| anyhow!(e))?;
    let tmp = std::env::temp_dir().join(format!("iam-ocr-{}", uuid::Uuid::new_v4().simple()));
    let total = pages.len();
    progress(0, total);
    let width = if eng == "visão" { 1500 } else { 0 };
    let (cfg2, pdf2, pages2, tmp2) = (cfg.clone(), pdf.to_path_buf(), pages.to_vec(), tmp.clone());
    let (imgs, renderer) =
        tokio::task::spawn_blocking(move || render_pages(&cfg2, &pdf2, &pages2, width, &tmp2)).await??;
    let mut done_pages: Vec<(usize, String)> = vec![];
    let mut failed = vec![];
    if eng == "tesseract" {
        let exe = tesseract(cfg).unwrap();
        let langs = tess_langs(&exe, &cfg.ocr.languages);
        let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2);
        let par = (cores.saturating_sub(1)).clamp(1, 12);
        let single = par > 1;
        let sem = std::sync::Arc::new(tokio::sync::Semaphore::new(par));
        let counter = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let mut handles = vec![];
        for (n, img) in imgs.clone() {
            let (exe, langs, sem) = (exe.clone(), langs.clone(), sem.clone());
            handles.push(tokio::spawn(async move {
                let _p = sem.acquire_owned().await;
                let r = tokio::task::spawn_blocking(move || tesseract_page(&exe, &img, &langs, single)).await;
                (n, r)
            }));
        }
        for h in handles {
            let (n, r) = h.await?;
            match r {
                Ok(Ok(t)) => done_pages.push((n, t)),
                _ => failed.push(n),
            }
            let d = counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
            progress(d, total);
        }
    } else {
        let ctx = ctx.unwrap();
        for (i, (n, img)) in imgs.iter().enumerate() {
            match crate::tools::vision::describe(ctx, &[img.display().to_string()], VISION_PROMPT).await {
                Ok((t, _)) => {
                    let t = if t.trim() == "[sem texto]" { String::new() } else { t };
                    done_pages.push((*n, t))
                }
                Err(_) => failed.push(*n),
            }
            progress(i + 1, total);
        }
    }
    let rendered: Vec<usize> = imgs.iter().map(|x| x.0).collect();
    failed.extend(pages.iter().filter(|p| !rendered.contains(p)));
    failed.sort();
    failed.dedup();
    done_pages.sort_by_key(|x| x.0);
    let _ = std::fs::remove_dir_all(&tmp);
    Ok(OcrResult {
        pages: done_pages,
        engine: eng.into(),
        renderer: renderer.into(),
        failed,
    })
}

// ---------------------------------------------------------------- status e instalação

pub fn status(cfg: &Config) -> String {
    let mut v = vec![];
    v.push(format!(
        "renderizador: {}",
        if pdfium(cfg).is_some() {
            "PDFium ✓".to_string()
        } else if which::which("pdftoppm").is_ok() {
            "pdftoppm (poppler) ✓".to_string()
        } else if which::which("mutool").is_ok() {
            "mutool ✓".to_string()
        } else {
            "só as imagens embutidas no PDF (rode `iam ocr install` para o PDFium, que lê qualquer PDF)".to_string()
        }
    ));
    match tesseract(cfg) {
        Some(p) => v.push(format!(
            "Tesseract: {} ✓ (idiomas: {})",
            p.display(),
            tess_langs(&p, &cfg.ocr.languages)
        )),
        None => v.push(format!(
            "Tesseract: não instalado ({})",
            if cfg!(windows) {
                "winget install UB-Mannheim.TesseractOCR; marque o idioma Portuguese no instalador"
            } else {
                "sudo apt install tesseract-ocr tesseract-ocr-por"
            }
        )),
    }
    v.push(format!(
        "modelo de visão: {}",
        if !cfg.roles.vision_enabled {
            "desligado".to_string()
        } else {
            cfg.roles.vision.clone().unwrap_or_else(|| "o próprio modelo do chat (se tiver visão)".into())
        }
    ));
    v.push(format!(
        "motor em uso: {}",
        match engine(cfg, true) {
            Ok(e) => e.to_string(),
            Err(e) => e,
        }
    ));
    v.join("\n")
}

/// Baixa o PDFium (bblanchon/pdfium-binaries) para ~/.iam/bin.
pub async fn install() -> Result<String> {
    let asset = if cfg!(windows) {
        "pdfium-win-x64.tgz"
    } else if cfg!(target_os = "macos") {
        if cfg!(target_arch = "aarch64") {
            "pdfium-mac-arm64.tgz"
        } else {
            "pdfium-mac-x64.tgz"
        }
    } else if cfg!(target_arch = "aarch64") {
        "pdfium-linux-arm64.tgz"
    } else {
        "pdfium-linux-x64.tgz"
    };
    let url = format!("https://github.com/bblanchon/pdfium-binaries/releases/latest/download/{asset}");
    let bytes = reqwest::Client::new()
        .get(&url)
        .timeout(std::time::Duration::from_secs(300))
        .send()
        .await?
        .error_for_status()?
        .bytes()
        .await?;
    let tmp = std::env::temp_dir().join(format!("iam-pdfium-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&tmp)?;
    let tgz = tmp.join(asset);
    std::fs::write(&tgz, &bytes)?;
    // tar vem no Windows 10+ e em todo Linux/macOS
    let st = std::process::Command::new("tar")
        .arg("-xzf")
        .arg(&tgz)
        .arg("-C")
        .arg(&tmp)
        .status()
        .context("não encontrei o comando tar para extrair o PDFium")?;
    if !st.success() {
        bail!("falha ao extrair {asset}");
    }
    let lib = pdfium_render::prelude::Pdfium::pdfium_platform_library_name();
    let found = ignore::WalkBuilder::new(&tmp)
        .build()
        .flatten()
        .find(|e| e.file_name() == lib.as_os_str())
        .map(|e| e.path().to_path_buf())
        .ok_or_else(|| anyhow!("{} não veio no pacote", lib.display()))?;
    let bin = crate::config::iam_home().join("bin");
    std::fs::create_dir_all(&bin)?;
    let dst = bin.join(&lib);
    std::fs::copy(&found, &dst)?;
    let _ = std::fs::remove_dir_all(&tmp);
    Ok(format!("PDFium instalado em {}", dst.display()))
}

#[cfg(test)]
mod t {
    #[test]
    fn ascii85_e_hex() {
        // "Man " em ASCII85 é "9jqo^"
        assert_eq!(super::ascii85(b"<~9jqo^~>"), b"Man ");
        assert_eq!(super::ascii85(b"9jqo^BlbD-BleB1DJ+*+F(f,q~>"), b"Man is distinguished");
        assert_eq!(super::asciihex(b"4D616E>"), b"Man");
    }

    #[test]
    fn motor_respeita_config() {
        let mut cfg = crate::config::Config::default();
        cfg.ocr.engine = "off".into();
        assert!(super::engine(&cfg, true).is_err());
        cfg.ocr.engine = "vision".into();
        cfg.roles.vision_enabled = false;
        assert!(super::engine(&cfg, true).is_err());
        cfg.roles.vision_enabled = true;
        assert_eq!(super::engine(&cfg, true).unwrap(), "visão");
        assert!(super::engine(&cfg, false).is_err());
    }
}
