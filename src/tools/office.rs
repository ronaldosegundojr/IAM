//! Revisão visual de documentos e gestão de dependências externas.

use super::{arg_str, Approval, ApprovalReq, Category, Tool, ToolCtx};
use crate::types::ToolSpec;
use anyhow::Result;
use async_trait::async_trait;
use serde_json::{json, Value};

pub struct PreviewDocument;

#[async_trait]
impl Tool for PreviewDocument {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "preview_document".into(),
            description: "Revisão visual de pptx/docx/xlsx/pdf: converte em imagens (LibreOffice), abre a prévia no painel do usuário e, com o modelo de visão, \
                aponta problemas por página (texto cortado, sobreposição, desalinhamento, contraste, números no formato errado, acentos corrompidos). \
                Rode depois de create_pptx/create_docx/create_xlsx, corrija o que apontar e rode de novo (no máximo 2 rodadas). Em planilhas também acusa erros de fórmula (#REF!, #DIV/0!)."
                .into(),
            parameters: json!({"type":"object","properties":{
                "path":{"type":"string"},
                "review":{"type":"boolean","description":"Pedir a revisão ao modelo de visão (padrão true)"},
                "focus":{"type":"string","description":"Algo específico para conferir"}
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
        let r = crate::preview::render(&ctx.cfg, &p, 1280).await?;
        let grids = crate::preview::grids(&r.pages, &r.dir, 6, 640)?;
        let mut out = format!(
            "Prévia de {} ({} página(s), {}). Imagens: {}\n[prévia: {}]",
            p.display(),
            r.pages.len(),
            r.engine,
            r.dir.display(),
            p.display()
        );
        let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        if ["xlsx", "xls", "ods", "csv"].contains(&ext.as_str()) {
            let errs = crate::preview::formula_errors(&r.pdf);
            if errs.is_empty() {
                out.push_str("\nFórmulas: nenhum erro visível.");
            } else {
                out.push_str(&format!("\nERROS DE FÓRMULA na planilha: {}. Corrija as fórmulas antes de entregar.", errs.join(", ")));
            }
        }
        if a["review"].as_bool() == Some(false) {
            return Ok(out);
        }
        if ctx.cfg.vision_model_for(&ctx.model).is_none() || ctx.vision_off.load(std::sync::atomic::Ordering::Relaxed) {
            out.push_str("\nSem modelo de visão ativo: a revisão automática não rodou. Confira os avisos de layout do gerador ou peça ao usuário para olhar a prévia.");
            return Ok(out);
        }
        out.push_str("\n\nREVISÃO VISUAL:");
        for (i, g) in grids.iter().enumerate().take(4) {
            let mut q = crate::preview::REVIEW_PROMPT.replace("{first}", &(i * 6 + 1).to_string());
            if let Some(f) = a["focus"].as_str().filter(|f| !f.is_empty()) {
                q.push_str(&format!(" Confira também: {f}."));
            }
            match crate::tools::vision::describe(ctx, &[g.display().to_string()], &q).await {
                Ok((t, _)) => out.push_str(&format!("\n{}", t.trim())),
                Err(e) => out.push_str(&format!("\n(páginas {}-{}: a revisão falhou: {e})", i * 6 + 1, i * 6 + 6)),
            }
        }
        out.push_str("\n\nCorrija os problemas reais na descrição do documento, gere de novo e confira mais uma vez. Problemas que não dá para resolver: conte ao usuário.");
        Ok(out)
    }
}

pub struct CheckEnvironment;

#[async_trait]
impl Tool for CheckEnvironment {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "check_environment".into(),
            description: "Mostra o sistema operacional, os gerenciadores de pacote e o que está ou não instalado (LibreOffice, Python, python-pptx, python-docx, \
                openpyxl, PyMuPDF, PDFium, Tesseract, Node, Git), com o comando de instalação certo para este sistema. Use antes de depender de um programa externo."
                .into(),
            parameters: json!({"type":"object","properties":{
                "names":{"type":"array","items":{"type":"string"},"description":"Só estes (vazio = todos)"}
            }}),
        }
    }
    fn category(&self) -> Category {
        Category::Read
    }
    async fn run(&self, a: Value, ctx: &ToolCtx) -> Result<String> {
        let names: Vec<String> = a["names"].as_array().map(|v| v.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
        let cfg = ctx.cfg.clone();
        let r = tokio::task::spawn_blocking(move || crate::deps::report(&cfg, &names)).await?;
        let mut s = format!("Sistema: {}\nGerenciadores de pacote: {}\n", r["os"].as_str().unwrap_or(""), r["package_managers"].as_array().map(|v| v.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join(", ")).unwrap_or_default());
        for d in r["deps"].as_array().cloned().unwrap_or_default() {
            let ok = d["installed"].as_bool().unwrap_or(false);
            s.push_str(&format!(
                "- {} [{}]: {}{}\n",
                d["label"].as_str().unwrap_or(""),
                d["name"].as_str().unwrap_or(""),
                if ok { "instalado" } else { "NÃO instalado" },
                if ok { String::new() } else { format!(" · instalar: {}", d["install"].as_str().unwrap_or("sem comando automático para este sistema")) }
            ));
        }
        s.push_str("Para instalar algo que falta, chame install_dependency (ele pergunta ao usuário antes).");
        Ok(s)
    }
}

pub struct InstallDependency;

#[async_trait]
impl Tool for InstallDependency {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "install_dependency".into(),
            description: "Instala um programa ou biblioteca que falta (libreoffice, python, python-pptx, python-docx, openpyxl, pymupdf, pdfium, tesseract, node, git) \
                com o comando certo para o sistema do usuário. SEMPRE pergunta ao usuário antes, em qualquer modo. Diga em reason para que precisa."
                .into(),
            parameters: json!({"type":"object","properties":{
                "name":{"type":"string"},
                "reason":{"type":"string","description":"Para que você precisa (aparece na pergunta ao usuário)"}
            },"required":["name"]}),
        }
    }
    fn category(&self) -> Category {
        Category::Meta // a própria ferramenta pergunta
    }
    fn subject(&self, a: &Value) -> String {
        a["name"].as_str().unwrap_or("").into()
    }
    async fn run(&self, a: Value, ctx: &ToolCtx) -> Result<String> {
        let name = arg_str(&a, "name")?;
        let Some(dep) = crate::deps::find(name) else {
            anyhow::bail!("não conheço '{name}'. Opções: {}", crate::deps::DEPS.iter().map(|d| d.name).collect::<Vec<_>>().join(", "));
        };
        let cfg = ctx.cfg.clone();
        if tokio::task::spawn_blocking(move || crate::deps::installed(&cfg, dep)).await? {
            return Ok(format!("{} já está instalado.", dep.label));
        }
        let Some(cmd) = crate::deps::install_command(dep) else {
            return Ok(format!(
                "Não há instalação automática de {} para {}. Peça ao usuário para instalar manualmente e avise para que serve: {}.",
                dep.label,
                crate::deps::os_description(),
                dep.why
            ));
        };
        let needs_sudo = cmd.starts_with("sudo ");
        if needs_sudo {
            let ok = std::process::Command::new("sudo").args(["-n", "true"]).status().map(|s| s.success()).unwrap_or(false);
            if !ok {
                return Ok(format!(
                    "Instalar {} precisa da senha de administrador, que o IAM não digita. Peça ao usuário para rodar no terminal:\n  {cmd}\ne avisar quando terminar.",
                    dep.label
                ));
            }
        }
        let key = format!("install:{}", dep.name);
        if !ctx.always.lock().await.contains(&key) {
            let reason = a["reason"].as_str().unwrap_or(dep.why);
            let req = ApprovalReq {
                tool: "install_dependency".into(),
                detail: format!("Instalar {} ({}) para {reason}.\nSistema: {}\nComando: {cmd}", dep.label, dep.size, crate::deps::os_description()),
                act: crate::permissions::Act::Download,
                outside: false,
                scope: dep.name.into(),
                wait_s: ctx.cfg.permissions.wait_s,
            };
            match ctx.approver.approve(&req).await {
                Approval::Once | Approval::Mode(_) => {}
                Approval::Always => {
                    ctx.always.lock().await.insert(key);
                }
                Approval::Deny => return Ok(format!("O usuário não quis instalar {}. Siga sem isso e explique o que ficou de fora.", dep.label)),
                Approval::Timeout => return Ok(format!("Sem resposta do usuário sobre instalar {}: não instalei. Siga sem isso e avise no final.", dep.label)),
            }
        }
        let _ = ctx.events.send(crate::types::AgentEvent::Info { message: format!("instalando {}: {cmd}", dep.label) });
        if dep.name == "pdfium" {
            return crate::ocr::install().await.map(|m| format!("{m}\n{} instalado.", dep.label));
        }
        let mut c = super::shell::shell_command(&cmd);
        c.stdin(std::process::Stdio::null()).kill_on_drop(true);
        #[cfg(windows)]
        {
            c.creation_flags(0x08000000);
        }
        let o = tokio::time::timeout(std::time::Duration::from_secs(1800), c.output()).await
            .map_err(|_| anyhow::anyhow!("a instalação passou de 30 minutos"))??;
        let txt = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
        let cfg = ctx.cfg.clone();
        let ok = tokio::task::spawn_blocking(move || crate::deps::installed(&cfg, dep)).await?;
        Ok(format!(
            "{} {}. Saída (fim):\n{}",
            dep.label,
            if ok { "instalado com sucesso" } else if o.status.success() { "instalado, mas ainda não detectado (pode precisar reabrir o IAM para atualizar o PATH)" } else { "NÃO foi instalado" },
            crate::types::truncate(txt.trim(), 1500)
        ))
    }
}
