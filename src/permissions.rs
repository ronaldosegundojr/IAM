//! Classificação de ações por risco, feita pelo IAM (não pelo modelo).
//!
//! Toda chamada de ferramenta vira uma classe de ação: leitura, edição, criação, remoção,
//! download, comando, envio/publicação ou sistema. O modo de permissão da conversa decide,
//! por classe, se a ação roda direto, pede autorização ou é bloqueada.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Act {
    Read,
    Edit,
    Exec,
    Create,
    Download,
    Send,
    Delete,
    System,
}

impl Act {
    pub fn key(self) -> &'static str {
        match self {
            Act::Read => "read",
            Act::Edit => "edit",
            Act::Exec => "exec",
            Act::Create => "create",
            Act::Download => "download",
            Act::Send => "send",
            Act::Delete => "delete",
            Act::System => "system",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Act::Read => "leitura",
            Act::Edit => "editar arquivo",
            Act::Exec => "rodar comando",
            Act::Create => "criar arquivo",
            Act::Download => "baixar/instalar",
            Act::Send => "enviar/publicar",
            Act::Delete => "remover",
            Act::System => "mexer no sistema",
        }
    }
}

/// allow | ask | deny para cada classe, usado no modo autônomo.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActPolicy {
    #[serde(default = "allow")]
    pub edit: String,
    #[serde(default = "allow")]
    pub exec: String,
    #[serde(default = "ask")]
    pub create: String,
    #[serde(default = "ask")]
    pub download: String,
    #[serde(default = "ask")]
    pub send: String,
    #[serde(default = "ask")]
    pub delete: String,
    #[serde(default = "ask")]
    pub system: String,
    /// edições e criações fora da pasta de trabalho
    #[serde(default = "ask")]
    pub outside: String,
}
fn allow() -> String {
    "allow".into()
}
fn ask() -> String {
    "ask".into()
}
impl Default for ActPolicy {
    fn default() -> Self {
        ActPolicy {
            edit: allow(),
            exec: allow(),
            create: ask(),
            download: ask(),
            send: ask(),
            delete: ask(),
            system: ask(),
            outside: ask(),
        }
    }
}
impl ActPolicy {
    pub fn get(&self, a: Act) -> &str {
        match a {
            Act::Read => "allow",
            Act::Edit => &self.edit,
            Act::Exec => &self.exec,
            Act::Create => &self.create,
            Act::Download => &self.download,
            Act::Send => &self.send,
            Act::Delete => &self.delete,
            Act::System => &self.system,
        }
    }
}

fn rank(p: &str) -> u8 {
    match p {
        "deny" => 2,
        "ask" => 1,
        _ => 0,
    }
}
pub fn stricter<'a>(a: &'a str, b: &'a str) -> &'a str {
    if rank(b) > rank(a) {
        b
    } else {
        a
    }
}

/// Divide uma linha de shell em comandos (; && || | e quebras de linha), respeitando aspas.
fn segments(cmd: &str) -> Vec<String> {
    let mut out = vec![];
    let mut cur = String::new();
    let mut q: Option<char> = None;
    let cs: Vec<char> = cmd.chars().collect();
    let mut i = 0;
    while i < cs.len() {
        let c = cs[i];
        if let Some(qc) = q {
            if c == qc {
                q = None;
            }
            cur.push(c);
        } else if c == '"' || c == '\'' {
            q = Some(c);
            cur.push(c);
        } else if c == ';' || c == '\n' || c == '|' || (c == '&' && cs.get(i + 1) == Some(&'&')) {
            if c == '&' || (c == '|' && cs.get(i + 1) == Some(&'|')) {
                i += 1;
            }
            out.push(std::mem::take(&mut cur));
        } else {
            cur.push(c);
        }
        i += 1;
    }
    out.push(cur);
    out.into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Redirecionamento para arquivo (> ou >>), ignorando 2>&1, >$null, >/dev/null e > nul.
fn redirects_to_file(seg: &str) -> bool {
    let mut q: Option<char> = None;
    let cs: Vec<char> = seg.chars().collect();
    for (i, &c) in cs.iter().enumerate() {
        if let Some(qc) = q {
            if c == qc {
                q = None;
            }
            continue;
        }
        if c == '"' || c == '\'' {
            q = Some(c);
            continue;
        }
        if c == '>' {
            let rest: String = cs[i + 1..].iter().collect();
            let rest = rest.trim_start_matches('>').trim_start();
            let low = rest.to_lowercase();
            if rest.starts_with('&')
                || low.starts_with("$null")
                || low.starts_with("/dev/null")
                || low.starts_with("nul")
            {
                continue;
            }
            if i > 0 && cs[i - 1].is_ascii_digit() && rest.starts_with('&') {
                continue;
            }
            return true;
        }
    }
    false
}

const READ_CMDS: &[&str] = &[
    "ls", "dir", "gci", "get-childitem", "cat", "type", "gc", "get-content", "head", "tail",
    "pwd", "cd", "chdir", "set-location", "sl", "pushd", "popd", "echo", "write-output",
    "write-host", "printf", "which", "where", "where.exe", "get-command", "gcm", "grep", "rg",
    "egrep", "findstr", "select-string", "sls", "wc", "sort", "sort-object", "uniq", "tree",
    "du", "df", "env", "printenv", "get-process", "ps", "whoami", "hostname", "date",
    "get-date", "systeminfo", "nvidia-smi", "test-path", "get-item", "gi", "get-itemproperty",
    "measure-object", "measure", "select-object", "select", "format-table", "ft",
    "format-list", "fl", "where-object", "?", "get-location", "gl", "resolve-path", "uname",
    "file", "stat", "sha256sum", "md5sum", "get-filehash", "certutil", "get-host", "ver",
    "lscpu", "free", "uptime", "id", "get-volume", "get-psdrive", "get-computerinfo",
    "convertfrom-json", "convertto-json", "out-string", "out-host", "more", "less", "jq",
    "get-wmiobject", "get-ciminstance", "ipconfig", "ping", "nslookup", "get-netipaddress",
    "realpath", "dirname", "basename", "true", "exit", "cls", "clear", "get-acl", "test-connection",
];

fn first_word(seg: &str) -> String {
    let s = seg.trim().trim_start_matches('&').trim();
    let w = s.split_whitespace().next().unwrap_or("");
    let w = w.trim_matches(|c| c == '"' || c == '\'' || c == '(' || c == '{');
    // caminho completo do executável: C:\...\python.exe → python
    let base = w.rsplit(['/', '\\']).next().unwrap_or(w).to_lowercase();
    base.strip_suffix(".exe").map(String::from).unwrap_or(base)
}

fn has_any(low: &str, pats: &[&str]) -> bool {
    pats.iter().any(|p| low.contains(p))
}

/// Classe de um único comando.
fn classify_segment(seg: &str) -> Act {
    let low = format!(" {} ", seg.to_lowercase());
    let w = first_word(seg);
    let words: Vec<&str> = low.split_whitespace().collect();
    let sub = words.get(1).copied().unwrap_or("");
    // sistema: desligar, registro, serviços, usuários, discos, matar processos, elevar privilégios
    if matches!(
        w.as_str(),
        "shutdown" | "restart-computer" | "stop-computer" | "reg" | "regedit" | "sc" | "bcdedit"
            | "diskpart" | "format" | "format-volume" | "takeown" | "icacls" | "sudo" | "runas"
            | "set-executionpolicy" | "taskkill" | "stop-process" | "kill" | "killall" | "pkill"
            | "stop-service" | "set-service" | "new-service" | "remove-service" | "net" | "netsh"
            | "schtasks" | "register-scheduledtask" | "set-itemproperty" | "new-itemproperty"
            | "remove-itemproperty" | "systemctl" | "service" | "mkfs" | "fdisk" | "dd"
            | "chown" | "useradd" | "userdel" | "passwd" | "setx" | "wsl" | "dism"
    ) || has_any(&low, &["hklm:", "hkcu:", "-recurse -force c:\\", " /system32"])
    {
        return Act::System;
    }
    // remoção
    if matches!(
        w.as_str(),
        "rm" | "rmdir" | "del" | "erase" | "rd" | "remove-item" | "ri" | "unlink" | "shred"
            | "clear-content" | "clc" | "clear-recyclebin"
    ) || (w == "git" && matches!(sub, "clean" | "rm"))
        || (w == "git" && sub == "reset" && low.contains("--hard"))
        || (w == "git" && sub == "branch" && low.contains(" -d "))
        || (w == "find" && (low.contains(" -delete") || low.contains("-exec rm")))
        || has_any(&low, &["os.remove(", "shutil.rmtree(", "os.unlink(", "unlink(", ".unlink()", "fs.rm", "fs.unlink", "rmsync("])
        || (matches!(w.as_str(), "pip" | "pip3" | "npm" | "winget" | "choco" | "apt" | "apt-get" | "brew")
            && matches!(sub, "uninstall" | "remove" | "rm" | "purge"))
    {
        return Act::Delete;
    }
    // download / instalação
    let pkg_install = (matches!(w.as_str(), "pip" | "pip3" | "uv" | "poetry" | "pipx" | "conda")
        && matches!(sub, "install" | "add" | "download" | "sync"))
        || (matches!(w.as_str(), "npm" | "pnpm" | "yarn" | "bun")
            && matches!(sub, "install" | "i" | "add" | "ci" | "update" | "upgrade"))
        || (matches!(w.as_str(), "npx" | "bunx" | "uvx"))
        || (matches!(w.as_str(), "cargo" | "go" | "gem" | "dotnet") && matches!(sub, "install" | "get" | "add"))
        || (matches!(w.as_str(), "winget" | "choco" | "scoop" | "apt" | "apt-get" | "brew" | "dnf" | "pacman" | "snap")
            && matches!(sub, "install" | "upgrade" | "update" | "-s" | "-sy" | "-syu"))
        || (w == "git" && matches!(sub, "clone" | "pull" | "fetch" | "submodule"))
        || (matches!(w.as_str(), "python" | "python3" | "py") && low.contains("-m pip install"))
        || (matches!(w.as_str(), "ollama" | "lms") && matches!(sub, "pull" | "get"))
        || (matches!(w.as_str(), "huggingface-cli" | "hf") && sub == "download");
    if pkg_install
        || matches!(
            w.as_str(),
            "curl" | "wget" | "invoke-webrequest" | "iwr" | "invoke-restmethod" | "irm"
                | "start-bitstransfer" | "aria2c" | "yt-dlp" | "youtube-dl" | "scp" | "rsync"
                | "install-module" | "install-package" | "save-module"
        )
        || has_any(&low, &["urlretrieve(", "requests.get(", "urllib.request", "downloadfile(", "net.webclient"])
    {
        // curl/irm só lendo uma API para a tela conta como download também: sai da máquina
        return Act::Download;
    }
    // envio / publicação
    if (w == "git" && matches!(sub, "push" | "send-email"))
        || (w == "gh" && words.iter().any(|x| matches!(*x, "create" | "merge" | "close" | "comment" | "edit" | "delete" | "release")))
        || (matches!(w.as_str(), "npm" | "cargo" | "twine" | "poetry") && sub == "publish")
        || matches!(w.as_str(), "ssh" | "send-mailmessage" | "ftp" | "sftp")
    {
        return Act::Send;
    }
    // criação de arquivos/pastas
    if matches!(
        w.as_str(),
        "mkdir" | "md" | "new-item" | "ni" | "touch" | "out-file" | "set-content" | "sc.exe"
            | "add-content" | "ac" | "tee" | "tee-object" | "cp" | "copy" | "copy-item" | "cpi"
            | "xcopy" | "robocopy" | "export-csv" | "expand-archive" | "compress-archive"
            | "tar" | "unzip" | "zip" | "7z" | "mklink" | "ln"
    ) || (w == "git" && matches!(sub, "init" | "worktree"))
        || has_any(&low, &["| out-file", "| set-content", "| tee", "| export-csv"])
        || redirects_to_file(seg)
    {
        return Act::Create;
    }
    // edição: mover/renomear, commits
    if matches!(w.as_str(), "mv" | "move" | "move-item" | "mi" | "ren" | "rename" | "rename-item" | "sed" | "attrib")
        || (w == "git" && matches!(sub, "commit" | "add" | "checkout" | "switch" | "merge" | "rebase" | "stash" | "restore" | "tag" | "mv"))
    {
        return Act::Edit;
    }
    // somente leitura
    if READ_CMDS.contains(&w.as_str())
        || (w == "git" && matches!(sub, "status" | "log" | "diff" | "show" | "branch" | "remote" | "rev-parse" | "ls-files" | "blame" | "config" | "describe"))
        || (matches!(w.as_str(), "pip" | "pip3") && matches!(sub, "list" | "show" | "freeze" | "check" | "--version" | "-v"))
        || (matches!(w.as_str(), "npm" | "pnpm" | "yarn") && matches!(sub, "list" | "ls" | "view" | "outdated" | "-v" | "--version"))
        || (w == "find" && !low.contains("-exec"))
        || words.iter().skip(1).all(|x| matches!(*x, "--version" | "-v" | "-version" | "version" | "--help" | "-h"))
            && words.len() > 1
        || (matches!(w.as_str(), "python" | "python3" | "py") && words.len() >= 2 && matches!(sub, "--version" | "-v"))
        || (matches!(w.as_str(), "cargo" | "rustc" | "node" | "go" | "java" | "dotnet" | "gcc") && matches!(sub, "--version" | "-v" | "version" | "--list-sdks"))
    {
        return Act::Read;
    }
    Act::Exec
}

/// Classe de uma linha de comando inteira: a mais arriscada entre os comandos encadeados.
pub fn classify_command(cmd: &str) -> Act {
    segments(cmd)
        .iter()
        .map(|s| classify_segment(s))
        .max()
        .unwrap_or(Act::Read)
}

/// Classe de uma ferramenta MCP pelo nome (o servidor não diz se a ação altera algo).
pub fn classify_mcp(name: &str) -> Act {
    let low = name.to_lowercase();
    let tail = low.rsplit("__").next().unwrap_or(&low);
    let has = |ws: &[&str]| ws.iter().any(|w| tail.contains(w));
    if has(&["delete", "remove", "trash", "destroy", "drop", "purge", "erase", "archive"]) {
        Act::Delete
    } else if has(&["download", "install", "clone", "pull"]) {
        Act::Download
    } else if has(&["send", "post", "publish", "push", "reply", "comment", "invite", "share", "submit", "merge", "pay", "transfer", "order"]) {
        Act::Send
    } else if has(&["create", "write", "upload", "add", "new", "insert", "save", "make", "generate"]) {
        Act::Create
    } else if has(&["update", "edit", "set", "rename", "move", "modify", "patch", "replace", "append"]) {
        Act::Edit
    } else if has(&["get", "list", "search", "read", "find", "fetch", "query", "describe", "view", "show", "count", "status", "info", "browse", "lookup", "retrieve"]) {
        Act::Read
    } else {
        Act::Exec
    }
}

/// Arquivo que uma ferramenta de escrita vai tocar (para decidir criar x editar e dentro x fora da pasta).
pub fn target_path(args: &Value) -> Option<String> {
    for k in ["path", "file", "file_path", "filename", "output", "dest", "out"] {
        if let Some(s) = args.get(k).and_then(|v| v.as_str()) {
            if !s.is_empty() {
                return Some(s.to_string());
            }
        }
    }
    None
}

pub fn is_inside(base: &Path, p: &Path) -> bool {
    let norm = |x: &Path| {
        let s = dunce_like(x);
        s.trim_end_matches(['/', '\\']).to_lowercase().replace('\\', "/")
    };
    let b = norm(base);
    let q = norm(p);
    q == b || q.starts_with(&format!("{b}/"))
}

fn dunce_like(p: &Path) -> String {
    let s = p
        .canonicalize()
        .or_else(|_| p.parent().map(|d| d.canonicalize().map(|c| c.join(p.file_name().unwrap_or_default()))).unwrap_or_else(|| Ok(p.to_path_buf())))
        .unwrap_or_else(|_| p.to_path_buf());
    let s = s.display().to_string();
    s.strip_prefix(r"\\?\").map(String::from).unwrap_or(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn commands() {
        use Act::*;
        let cases = [
            (r#"python --version; pip list | Select-String -Pattern "openpyxl|pptx|matplotlib""#, Read),
            ("git status && git diff", Read),
            ("ls -la", Read),
            ("Get-ChildItem -Recurse | Measure-Object", Read),
            ("python gerar.py", Exec),
            ("python -c \"print(1)\"", Exec),
            ("pip install openpyxl python-pptx", Download),
            ("python -m pip install pandas", Download),
            ("curl -L https://x/y.zip -o y.zip", Download),
            ("Invoke-WebRequest https://x -OutFile a.zip", Download),
            ("rm -rf build", Delete),
            ("Remove-Item -Recurse .\\out", Delete),
            ("del /q *.tmp", Delete),
            ("git reset --hard HEAD~1", Delete),
            ("mkdir saida", Create),
            ("echo oi > nota.txt", Create),
            ("dir 2>&1", Read),
            ("dir > $null", Read),
            ("New-Item -ItemType Directory out", Create),
            ("git commit -m x", Edit),
            ("git push origin main", Send),
            ("Stop-Process -Name chrome", System),
            ("shutdown /s /t 0", System),
            ("C:\\Python312\\python.exe --version", Read),
            ("npx create-react-app x", Download),
            ("echo 'a; rm -rf /' ", Read),
        ];
        for (c, want) in cases {
            assert_eq!(classify_command(c), want, "{c}");
        }
    }
    #[test]
    fn mcp() {
        assert_eq!(classify_mcp("mcp__gmail__send_email"), Act::Send);
        assert_eq!(classify_mcp("mcp__drive__search_files"), Act::Read);
        assert_eq!(classify_mcp("mcp__notion__create_page"), Act::Create);
        assert_eq!(classify_mcp("mcp__x__delete_item"), Act::Delete);
    }
}

#[cfg(test)]
mod policy_tests {
    use super::Act;
    #[test]
    fn modes() {
        let cfg = crate::config::Config::default();
        let p = |m: &str, a: Act, o: bool| crate::tools::policy_for(&cfg, m, a, o);
        assert_eq!(p("ask", Act::Read, false), "allow");
        assert_eq!(p("ask", Act::Exec, false), "ask");
        assert_eq!(p("autonomo", Act::Exec, false), "allow");
        assert_eq!(p("autonomo", Act::Edit, false), "allow");
        assert_eq!(p("autonomo", Act::Edit, true), "ask");
        assert_eq!(p("autonomo", Act::Create, false), "ask");
        assert_eq!(p("autonomo", Act::Delete, false), "ask");
        assert_eq!(p("autonomo", Act::Download, false), "ask");
        assert_eq!(p("yolo", Act::Delete, false), "allow");
        assert_eq!(p("yolo", Act::System, false), "ask");
        assert_eq!(p("plan", Act::Edit, false), "deny");
        assert_eq!(p("auto-edit", Act::Create, false), "allow");
        assert_eq!(p("auto-edit", Act::Create, true), "ask");
    }
}
