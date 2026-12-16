//! Controle da área de trabalho: captura de tela, mouse, teclado e janelas.
//! Windows: PowerShell + user32 (sem instalar nada). Linux: xdotool + (import | scrot | gnome-screenshot).
//! As coordenadas são em pixels da captura de tela (o processo se declara "DPI aware" no Windows).

use super::{Category, Tool, ToolCtx};
use crate::types::ToolSpec;
use anyhow::{anyhow, bail, Result};
use async_trait::async_trait;
use serde_json::{json, Value};

pub struct Desktop;

pub fn is_mutating(a: &Value) -> bool {
    !matches!(
        a["action"].as_str().unwrap_or(""),
        "screenshot" | "windows" | "screen_size" | "cursor"
    )
}

/// Código de tecla virtual do Windows para um nome ("ctrl", "enter", "f5", "a", "7").
fn vk(name: &str) -> Option<u8> {
    let n = name.trim().to_lowercase();
    Some(match n.as_str() {
        "ctrl" | "control" => 0x11,
        "shift" => 0x10,
        "alt" => 0x12,
        "win" | "windows" | "super" | "meta" | "cmd" => 0x5B,
        "enter" | "return" => 0x0D,
        "tab" => 0x09,
        "esc" | "escape" => 0x1B,
        "backspace" => 0x08,
        "delete" | "del" => 0x2E,
        "insert" => 0x2D,
        "space" | "espaco" | "espaço" => 0x20,
        "up" | "cima" => 0x26,
        "down" | "baixo" => 0x28,
        "left" | "esquerda" => 0x25,
        "right" | "direita" => 0x27,
        "home" => 0x24,
        "end" => 0x23,
        "pageup" => 0x21,
        "pagedown" => 0x22,
        "printscreen" => 0x2C,
        "capslock" => 0x14,
        _ => {
            if let Some(f) = n.strip_prefix('f').and_then(|x| x.parse::<u8>().ok()) {
                if (1..=24).contains(&f) {
                    return Some(0x6F + f);
                }
            }
            let mut ch = n.chars();
            match (ch.next(), ch.next()) {
                (Some(c), None) if c.is_ascii_alphanumeric() => c.to_ascii_uppercase() as u8,
                _ => return None,
            }
        }
    })
}

/// Nome xdotool para Linux.
fn xkey(name: &str) -> String {
    match name.trim().to_lowercase().as_str() {
        "ctrl" | "control" => "ctrl".into(),
        "win" | "windows" | "meta" | "cmd" => "super".into(),
        "enter" => "Return".into(),
        "esc" => "Escape".into(),
        "del" => "Delete".into(),
        "pageup" => "Prior".into(),
        "pagedown" => "Next".into(),
        "up" => "Up".into(),
        "down" => "Down".into(),
        "left" => "Left".into(),
        "right" => "Right".into(),
        o => o.to_string(),
    }
}

const PS_HEAD: &str = r#"
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.Encoding]::UTF8
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
Add-Type @'
using System; using System.Runtime.InteropServices; using System.Text;
public static class IamU {
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern bool GetCursorPos(out POINT p);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, int x, int y, int d, IntPtr e);
  [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte s, uint f, IntPtr e);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int c);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X; public int Y; }
}
'@
[void][IamU]::SetProcessDPIAware()
"#;

fn ps_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

async fn run_ps(script: &str) -> Result<String> {
    use base64::Engine;
    let full = format!("{PS_HEAD}\n{script}");
    let utf16: Vec<u8> = full.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    let enc = base64::engine::general_purpose::STANDARD.encode(utf16);
    let exe = if which::which("pwsh").is_ok() { "pwsh" } else { "powershell" };
    let out = tokio::process::Command::new(exe)
        .args(["-NoProfile", "-NonInteractive", "-STA", "-EncodedCommand", &enc])
        .output()
        .await?;
    let so = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if !out.status.success() {
        bail!("{}\n{}", so, String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(so)
}

async fn run_sh(cmd: &str) -> Result<String> {
    let out = tokio::process::Command::new("sh").args(["-c", cmd]).output().await?;
    if !out.status.success() {
        bail!("{}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn shot_path() -> Result<std::path::PathBuf> {
    let dir = crate::config::iam_home().join("screenshots");
    std::fs::create_dir_all(&dir)?;
    Ok(dir.join(format!("tela-{}.png", chrono::Local::now().format("%Y%m%d-%H%M%S"))))
}

fn xy(a: &Value) -> Result<(i64, i64)> {
    Ok((
        a["x"].as_i64().ok_or_else(|| anyhow!("x obrigatório"))?,
        a["y"].as_i64().ok_or_else(|| anyhow!("y obrigatório"))?,
    ))
}

#[async_trait]
impl Tool for Desktop {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "desktop".into(),
            description: "Controla a área de trabalho do computador (programas fora do navegador e do terminal). \
                Ações: screenshot (salva a tela em PNG; depois use a ferramenta vision para ver), screen_size, cursor, \
                windows (janelas abertas), focus{title} (traz uma janela para frente), move{x,y}, click{x,y,button?: left|right|middle, double?}, \
                drag{x,y,x2,y2}, scroll{dy, x?, y?}, type{text}, key{keys: ex. \"ctrl+c\", \"alt+tab\", \"win+r\", \"enter\"}. \
                Fluxo: screenshot → vision (onde está o botão?) → click → screenshot para conferir. \
                Prefira bash/arquivos/browser quando der: são mais rápidos e confiáveis."
                .into(),
            parameters: json!({"type":"object","properties":{
                "action":{"type":"string","enum":["screenshot","screen_size","cursor","windows","focus","move","click","drag","scroll","type","key"]},
                "x":{"type":"integer"},"y":{"type":"integer"},"x2":{"type":"integer"},"y2":{"type":"integer"},
                "button":{"type":"string","enum":["left","right","middle"]},"double":{"type":"boolean"},
                "dy":{"type":"integer","description":"positivo = rolar para baixo"},
                "text":{"type":"string"},"keys":{"type":"string"},"title":{"type":"string","description":"trecho do título da janela"}
            },"required":["action"]}),
        }
    }
    fn category(&self) -> Category {
        Category::Exec
    }
    fn subject(&self, a: &Value) -> String {
        let act = a["action"].as_str().unwrap_or("");
        match act {
            "type" => format!("digitar \"{}\"", crate::types::truncate(a["text"].as_str().unwrap_or(""), 80)),
            "key" => format!("teclas {}", a["keys"].as_str().unwrap_or("")),
            "focus" => format!("focar janela {}", a["title"].as_str().unwrap_or("")),
            "click" | "move" => format!("{act} em {},{}", a["x"], a["y"]),
            _ => act.to_string(),
        }
    }
    async fn run(&self, a: Value, _ctx: &ToolCtx) -> Result<String> {
        let action = a["action"].as_str().unwrap_or("screenshot");
        if cfg!(windows) {
            self.run_windows(action, &a).await
        } else {
            self.run_linux(action, &a).await
        }
    }
}

impl Desktop {
    async fn run_windows(&self, action: &str, a: &Value) -> Result<String> {
        let script = match action {
            "screenshot" => {
                let p = shot_path()?;
                format!(
                    "$b=[System.Windows.Forms.SystemInformation]::VirtualScreen; $bmp=New-Object System.Drawing.Bitmap $b.Width,$b.Height; \
                     $g=[System.Drawing.Graphics]::FromImage($bmp); $g.CopyFromScreen($b.Left,$b.Top,0,0,$bmp.Size); \
                     $bmp.Save({}, [System.Drawing.Imaging.ImageFormat]::Png); \"tela $($b.Width)x$($b.Height) (origem $($b.Left),$($b.Top); some a origem às coordenadas da imagem para clicar) salva em {}\"",
                    ps_quote(&p.display().to_string()),
                    p.display()
                )
            }
            "screen_size" => "$b=[System.Windows.Forms.SystemInformation]::VirtualScreen; \"$($b.Width)x$($b.Height) (origem $($b.Left),$($b.Top))\"".into(),
            "cursor" => "$p=New-Object IamU+POINT; [void][IamU]::GetCursorPos([ref]$p); \"$($p.X),$($p.Y)\"".into(),
            "windows" => "Get-Process | Where-Object { $_.MainWindowTitle } | ForEach-Object { \"$($_.ProcessName) — $($_.MainWindowTitle)\" }".into(),
            "focus" => {
                let t = a["title"].as_str().ok_or_else(|| anyhow!("title obrigatório"))?;
                format!(
                    "$p=Get-Process | Where-Object {{ $_.MainWindowTitle -like ('*'+{}+'*') }} | Select-Object -First 1; \
                     if(-not $p){{ throw 'janela não encontrada' }}; [void][IamU]::ShowWindow($p.MainWindowHandle,9); \
                     [void][IamU]::SetForegroundWindow($p.MainWindowHandle); \"focada: $($p.MainWindowTitle)\"",
                    ps_quote(t)
                )
            }
            "move" => {
                let (x, y) = xy(a)?;
                format!("[void][IamU]::SetCursorPos({x},{y}); 'ok'")
            }
            "click" => {
                let (x, y) = xy(a)?;
                let (d, u) = match a["button"].as_str().unwrap_or("left") {
                    "right" => (0x0008, 0x0010),
                    "middle" => (0x0020, 0x0040),
                    _ => (0x0002, 0x0004),
                };
                let n = if a["double"].as_bool().unwrap_or(false) { 2 } else { 1 };
                format!(
                    "[void][IamU]::SetCursorPos({x},{y}); Start-Sleep -Milliseconds 60; \
                     1..{n} | ForEach-Object {{ [IamU]::mouse_event({d},0,0,0,[IntPtr]::Zero); Start-Sleep -Milliseconds 30; [IamU]::mouse_event({u},0,0,0,[IntPtr]::Zero); Start-Sleep -Milliseconds 80 }}; 'clicado em {x},{y}'"
                )
            }
            "drag" => {
                let (x, y) = xy(a)?;
                let (x2, y2) = (a["x2"].as_i64().unwrap_or(x), a["y2"].as_i64().unwrap_or(y));
                format!(
                    "[void][IamU]::SetCursorPos({x},{y}); [IamU]::mouse_event(2,0,0,0,[IntPtr]::Zero); \
                     for($i=1;$i -le 20;$i++){{ [void][IamU]::SetCursorPos([int]({x}+({x2}-{x})*$i/20),[int]({y}+({y2}-{y})*$i/20)); Start-Sleep -Milliseconds 15 }}; \
                     [IamU]::mouse_event(4,0,0,0,[IntPtr]::Zero); 'arrastado'"
                )
            }
            "scroll" => {
                let dy = a["dy"].as_i64().unwrap_or(5);
                let pos = match (a["x"].as_i64(), a["y"].as_i64()) {
                    (Some(x), Some(y)) => format!("[void][IamU]::SetCursorPos({x},{y}); "),
                    _ => String::new(),
                };
                format!("{pos}[IamU]::mouse_event(0x0800,0,0,{},[IntPtr]::Zero); 'rolado'", -dy * 120)
            }
            "type" => {
                let t = a["text"].as_str().unwrap_or("");
                // SendKeys: caracteres especiais vão entre chaves
                let mut esc = String::new();
                for ch in t.chars() {
                    match ch {
                        '+' | '^' | '%' | '~' | '(' | ')' | '{' | '}' | '[' | ']' => {
                            esc.push('{');
                            esc.push(ch);
                            esc.push('}')
                        }
                        '\n' => esc.push_str("{ENTER}"),
                        '\t' => esc.push_str("{TAB}"),
                        c => esc.push(c),
                    }
                }
                format!(
                    "[System.Windows.Forms.SendKeys]::SendWait({}); 'digitado {} caracteres'",
                    ps_quote(&esc),
                    t.chars().count()
                )
            }
            "key" => {
                let keys = a["keys"].as_str().ok_or_else(|| anyhow!("keys obrigatório"))?;
                let codes: Vec<u8> = keys
                    .split('+')
                    .map(|k| vk(k).ok_or_else(|| anyhow!("tecla desconhecida: {k}")))
                    .collect::<Result<_>>()?;
                let down: String = codes.iter().map(|c| format!("[IamU]::keybd_event({c},0,0,[IntPtr]::Zero); ")).collect();
                let up: String = codes.iter().rev().map(|c| format!("[IamU]::keybd_event({c},0,2,[IntPtr]::Zero); ")).collect();
                format!("{down}Start-Sleep -Milliseconds 50; {up}'teclas {keys}'")
            }
            o => bail!("ação desconhecida: {o}"),
        };
        run_ps(&script).await
    }

    async fn run_linux(&self, action: &str, a: &Value) -> Result<String> {
        let need = |b: &str| -> Result<()> {
            if which::which(b).is_err() {
                bail!("{b} não instalado (ex.: sudo apt install xdotool imagemagick)");
            }
            Ok(())
        };
        match action {
            "screenshot" => {
                let p = shot_path()?;
                let ps = p.display().to_string();
                let cmd = if which::which("import").is_ok() {
                    format!("import -window root '{ps}'")
                } else if which::which("scrot").is_ok() {
                    format!("scrot -o '{ps}'")
                } else if which::which("gnome-screenshot").is_ok() {
                    format!("gnome-screenshot -f '{ps}'")
                } else {
                    bail!("instale imagemagick, scrot ou gnome-screenshot para capturar a tela");
                };
                run_sh(&cmd).await?;
                Ok(format!("tela salva em {ps}"))
            }
            _ => {
                need("xdotool")?;
                let cmd = match action {
                    "screen_size" => "xdotool getdisplaygeometry".to_string(),
                    "cursor" => "xdotool getmouselocation".to_string(),
                    "windows" => "xdotool search --onlyvisible --name '.' getwindowname %@ 2>/dev/null | sort -u".to_string(),
                    "focus" => format!(
                        "xdotool search --name {} windowactivate --sync",
                        shell_quote(a["title"].as_str().unwrap_or(""))
                    ),
                    "move" => {
                        let (x, y) = xy(a)?;
                        format!("xdotool mousemove {x} {y}")
                    }
                    "click" => {
                        let (x, y) = xy(a)?;
                        let b = match a["button"].as_str().unwrap_or("left") {
                            "right" => 3,
                            "middle" => 2,
                            _ => 1,
                        };
                        let rep = if a["double"].as_bool().unwrap_or(false) { 2 } else { 1 };
                        format!("xdotool mousemove {x} {y} click --repeat {rep} {b}")
                    }
                    "drag" => {
                        let (x, y) = xy(a)?;
                        format!(
                            "xdotool mousemove {x} {y} mousedown 1 mousemove {} {} mouseup 1",
                            a["x2"].as_i64().unwrap_or(x),
                            a["y2"].as_i64().unwrap_or(y)
                        )
                    }
                    "scroll" => {
                        let dy = a["dy"].as_i64().unwrap_or(5);
                        let b = if dy > 0 { 5 } else { 4 };
                        format!("xdotool click --repeat {} {b}", dy.abs())
                    }
                    "type" => format!("xdotool type --delay 8 -- {}", shell_quote(a["text"].as_str().unwrap_or(""))),
                    "key" => {
                        let k: Vec<String> = a["keys"].as_str().unwrap_or("").split('+').map(xkey).collect();
                        format!("xdotool key {}", k.join("+"))
                    }
                    o => bail!("ação desconhecida: {o}"),
                };
                let out = run_sh(&cmd).await?;
                Ok(if out.is_empty() { "ok".into() } else { out })
            }
        }
    }
}

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

#[cfg(test)]
mod t {
    #[test]
    fn teclas() {
        assert_eq!(super::vk("ctrl"), Some(0x11));
        assert_eq!(super::vk("f5"), Some(0x74));
        assert_eq!(super::vk("a"), Some(b'A'));
        assert_eq!(super::vk("7"), Some(b'7'));
        assert_eq!(super::vk("nada"), None);
    }
}
