//! Dependências externas (LibreOffice, Python e bibliotecas, Node, Tesseract…):
//! detecta o sistema, diz o que falta e instala com o comando certo para o SO,
//! sempre perguntando ao usuário antes.

use crate::config::Config;
use serde_json::{json, Value};
use std::path::PathBuf;

pub struct Dep {
    pub name: &'static str,
    pub label: &'static str,
    pub size: &'static str,
    pub why: &'static str,
}

pub const DEPS: &[Dep] = &[
    Dep { name: "libreoffice", label: "LibreOffice", size: "~350 MB", why: "converter pptx/docx/xlsx em PDF e imagens para a prévia e a revisão visual" },
    Dep { name: "python", label: "Python 3", size: "~30 MB", why: "rodar os geradores de pptx/docx e scripts" },
    Dep { name: "python-pptx", label: "python-pptx", size: "~1 MB", why: "gerar apresentações (create_pptx)" },
    Dep { name: "python-docx", label: "python-docx", size: "~1 MB", why: "gerar documentos Word (create_docx)" },
    Dep { name: "openpyxl", label: "openpyxl", size: "~1 MB", why: "ler e editar planilhas existentes em Python" },
    Dep { name: "pymupdf", label: "PyMuPDF", size: "~20 MB", why: "transformar páginas de PDF em imagens (alternativa ao PDFium)" },
    Dep { name: "pdfium", label: "PDFium", size: "~6 MB", why: "transformar PDF em imagens (prévia e OCR)" },
    Dep { name: "tesseract", label: "Tesseract OCR", size: "~60 MB", why: "ler PDFs escaneados" },
    Dep { name: "node", label: "Node.js LTS", size: "~30 MB", why: "rodar projetos e ferramentas JavaScript" },
    Dep { name: "git", label: "Git", size: "~60 MB", why: "versionar e clonar repositórios" },
];

pub fn find(name: &str) -> Option<&'static Dep> {
    let n = name.trim().to_lowercase().replace(['_', ' '], "-");
    let n = match n.as_str() {
        "soffice" | "libre-office" => "libreoffice",
        "pptx" => "python-pptx",
        "docx" => "python-docx",
        "fitz" | "mupdf" => "pymupdf",
        "nodejs" | "npm" => "node",
        "ocr" => "tesseract",
        "python3" | "py" => "python",
        x => x,
    }
    .to_string();
    DEPS.iter().find(|d| d.name == n)
}

/// Sistema operacional legível ("Windows 11 Pro 23H2", "Ubuntu 24.04", "macOS 14.5").
pub fn os_description() -> String {
    let name = sysinfo::System::long_os_version()
        .or_else(sysinfo::System::name)
        .unwrap_or_else(|| std::env::consts::OS.to_string());
    format!("{name} ({})", std::env::consts::ARCH)
}

pub fn linux_pm() -> Option<&'static str> {
    ["apt-get", "dnf", "pacman", "zypper"].into_iter().find(|p| which::which(p).is_ok())
}

pub fn package_managers() -> Vec<&'static str> {
    ["winget", "choco", "scoop", "brew", "apt-get", "dnf", "pacman", "zypper"]
        .into_iter()
        .filter(|p| which::which(p).is_ok())
        .collect()
}

pub fn soffice() -> Option<PathBuf> {
    for n in ["soffice", "libreoffice"] {
        if let Ok(p) = which::which(n) {
            return Some(p);
        }
    }
    let cands: Vec<PathBuf> = if cfg!(windows) {
        ["ProgramFiles", "ProgramFiles(x86)"]
            .iter()
            .filter_map(|v| std::env::var(v).ok())
            .map(|p| PathBuf::from(p).join("LibreOffice").join("program").join("soffice.exe"))
            .collect()
    } else if cfg!(target_os = "macos") {
        vec![PathBuf::from("/Applications/LibreOffice.app/Contents/MacOS/soffice")]
    } else {
        vec![PathBuf::from("/usr/bin/soffice"), PathBuf::from("/usr/lib/libreoffice/program/soffice"), PathBuf::from("/opt/libreoffice/program/soffice")]
    };
    cands.into_iter().find(|p| p.exists())
}

pub fn python() -> Option<&'static str> {
    ["python", "python3", "py"].into_iter().find(|p| {
        which::which(p).is_ok()
            && std::process::Command::new(p)
                .arg("--version")
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false)
    })
}

fn py_has(module: &str) -> bool {
    python()
        .map(|py| {
            std::process::Command::new(py)
                .args(["-c", &format!("import {module}")])
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false)
        })
        .unwrap_or(false)
}

pub fn installed(cfg: &Config, d: &Dep) -> bool {
    match d.name {
        "libreoffice" => soffice().is_some(),
        "python" => python().is_some(),
        "python-pptx" => py_has("pptx"),
        "python-docx" => py_has("docx"),
        "openpyxl" => py_has("openpyxl"),
        "pymupdf" => py_has("fitz"),
        "pdfium" => crate::ocr::pdfium_available(cfg),
        "tesseract" => crate::ocr::tesseract(cfg).is_some(),
        "node" => which::which("node").is_ok(),
        "git" => which::which("git").is_ok(),
        _ => false,
    }
}

/// Comando de instalação para este sistema. None = não há como instalar sozinho aqui.
pub fn install_command(d: &Dep) -> Option<String> {
    let py = python().unwrap_or(if cfg!(windows) { "python" } else { "python3" });
    let pip = |pkg: &str| format!("{py} -m pip install --user --upgrade {pkg}");
    match d.name {
        "python-pptx" => return Some(pip("python-pptx")),
        "python-docx" => return Some(pip("python-docx")),
        "openpyxl" => return Some(pip("openpyxl")),
        "pymupdf" => return Some(pip("pymupdf")),
        "pdfium" => return Some("iam ocr install".into()),
        _ => {}
    }
    if cfg!(windows) {
        let id = match d.name {
            "libreoffice" => "TheDocumentFoundation.LibreOffice",
            "python" => "Python.Python.3.12",
            "tesseract" => "UB-Mannheim.TesseractOCR",
            "node" => "OpenJS.NodeJS.LTS",
            "git" => "Git.Git",
            _ => return None,
        };
        if which::which("winget").is_ok() {
            return Some(format!("winget install -e --id {id} --accept-package-agreements --accept-source-agreements --disable-interactivity"));
        }
        if which::which("choco").is_ok() {
            let c = match d.name { "libreoffice" => "libreoffice-fresh", "python" => "python", "tesseract" => "tesseract", "node" => "nodejs-lts", _ => "git" };
            return Some(format!("choco install -y {c}"));
        }
        return None;
    }
    if cfg!(target_os = "macos") {
        let b = match d.name {
            "libreoffice" => "--cask libreoffice",
            "python" => "python",
            "tesseract" => "tesseract tesseract-lang",
            "node" => "node",
            "git" => "git",
            _ => return None,
        };
        return which::which("brew").is_ok().then(|| format!("brew install {b}"));
    }
    let pm = linux_pm()?;
    let pkgs = match (pm, d.name) {
        (_, "python") => "python3 python3-pip",
        ("pacman", "libreoffice") => "libreoffice-fresh",
        ("apt-get", "libreoffice") => "libreoffice-impress libreoffice-writer libreoffice-calc",
        (_, "libreoffice") => "libreoffice",
        ("apt-get", "tesseract") => "tesseract-ocr tesseract-ocr-por",
        ("dnf", "tesseract") => "tesseract tesseract-langpack-por",
        (_, "tesseract") => "tesseract",
        ("apt-get", "node") => "nodejs npm",
        (_, "node") => "nodejs npm",
        (_, "git") => "git",
        _ => return None,
    };
    let inst = match pm {
        "apt-get" => "apt-get install -y",
        "dnf" => "dnf install -y",
        "pacman" => "pacman -S --noconfirm",
        _ => "zypper install -y",
    };
    Some(format!("sudo {inst} {pkgs}"))
}

pub fn report(cfg: &Config, only: &[String]) -> Value {
    let list: Vec<&Dep> = if only.is_empty() {
        DEPS.iter().collect()
    } else {
        only.iter().filter_map(|n| find(n)).collect()
    };
    json!({
        "os": os_description(),
        "family": std::env::consts::OS,
        "package_managers": package_managers(),
        "deps": list.iter().map(|d| json!({
            "name": d.name, "label": d.label, "installed": installed(cfg, d),
            "size": d.size, "why": d.why, "install": install_command(d),
        })).collect::<Vec<_>>(),
    })
}

/// Mensagem padrão quando uma ferramenta precisa de algo que não está instalado.
pub fn missing_msg(name: &str) -> String {
    let d = find(name);
    format!(
        "DEPENDÊNCIA AUSENTE: {} ({}). Chame install_dependency com name=\"{}\": ele pergunta ao usuário se pode instalar e roda o comando certo para {}. Não instale de outro jeito.",
        d.map(|d| d.label).unwrap_or(name),
        d.map(|d| d.why).unwrap_or(""),
        d.map(|d| d.name).unwrap_or(name),
        os_description()
    )
}
