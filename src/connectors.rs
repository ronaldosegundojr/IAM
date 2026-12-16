//! Conectores: servidores MCP remotos (os mesmos que o Claude usa) com login OAuth 2.1
//! (descoberta de metadados, registro dinâmico de cliente, PKCE, callback local e renovação de token).

use crate::color::Stylize;
use crate::config::{iam_home, Config};
use anyhow::{anyhow, bail, Context, Result};
use base64::Engine;
use clap::Subcommand;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::Digest;
use std::path::PathBuf;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// (nome, url, descrição)
pub const CATALOG: &[(&str, &str, &str)] = &[
    (
        "notion",
        "https://mcp.notion.com/mcp",
        "Páginas, bancos de dados e busca no Notion",
    ),
    (
        "linear",
        "https://mcp.linear.app/mcp",
        "Issues, projetos e ciclos do Linear",
    ),
    (
        "atlassian",
        "https://mcp.atlassian.com/v1/sse",
        "Jira e Confluence",
    ),
    (
        "asana",
        "https://mcp.asana.com/sse",
        "Tarefas e projetos do Asana",
    ),
    (
        "github",
        "https://api.githubcopilot.com/mcp/",
        "Repositórios, issues e PRs (OAuth ou token)",
    ),
    (
        "sentry",
        "https://mcp.sentry.dev/mcp",
        "Erros e performance no Sentry",
    ),
    (
        "stripe",
        "https://mcp.stripe.com",
        "Pagamentos, clientes e assinaturas",
    ),
    (
        "intercom",
        "https://mcp.intercom.com/mcp",
        "Conversas e tickets do Intercom",
    ),
    ("canva", "https://mcp.canva.com/mcp", "Designs do Canva"),
    (
        "monday",
        "https://mcp.monday.com/sse",
        "Quadros do monday.com",
    ),
    ("attio", "https://mcp.attio.com/mcp", "CRM Attio"),
    (
        "huggingface",
        "https://huggingface.co/mcp",
        "Modelos, datasets e Spaces do Hugging Face",
    ),
    ("jam", "https://mcp.jam.dev/mcp", "Gravações de bugs do Jam"),
    (
        "context7",
        "https://mcp.context7.com/mcp",
        "Documentação atualizada de bibliotecas (sem login)",
    ),
    (
        "cloudflare-docs",
        "https://docs.mcp.cloudflare.com/mcp",
        "Documentação da Cloudflare (sem login)",
    ),
];

#[derive(Subcommand)]
pub enum ConnCmd {
    /// Catálogo e conectores instalados
    List,
    /// Adiciona um conector do catálogo (ou uma URL) e faz login se precisar
    Add {
        name_or_url: String,
        #[arg(long)]
        name: Option<String>,
        /// Não abrir o login agora
        #[arg(long)]
        no_login: bool,
    },
    /// Faz (ou refaz) o login OAuth
    Login { name: String },
    /// Apaga o token salvo
    Logout { name: String },
    /// Remove o conector
    Remove { name: String },
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Token {
    pub access_token: String,
    #[serde(default)]
    pub refresh_token: Option<String>,
    #[serde(default)]
    pub expires_at: Option<i64>,
    pub client_id: String,
    #[serde(default)]
    pub client_secret: Option<String>,
    pub token_endpoint: String,
    #[serde(default)]
    pub resource: String,
}

fn token_path(name: &str) -> PathBuf {
    iam_home()
        .join("oauth")
        .join(format!("{}.json", crate::mcp::sanitize(name)))
}

pub fn load_token(name: &str) -> Option<Token> {
    std::fs::read_to_string(token_path(name))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
}

fn save_token(name: &str, t: &Token) -> Result<()> {
    let p = token_path(name);
    std::fs::create_dir_all(p.parent().unwrap())?;
    std::fs::write(&p, serde_json::to_string_pretty(t)?)?;
    Ok(())
}

/// Token válido para o servidor (renova se expirado). None = servidor sem login salvo.
pub async fn access_token(name: &str) -> Option<String> {
    let mut t = load_token(name)?;
    let now = chrono::Utc::now().timestamp();
    if t.expires_at.map(|e| e - 60 < now).unwrap_or(false) {
        if let Some(rt) = t.refresh_token.clone() {
            let mut form = vec![
                ("grant_type", "refresh_token".to_string()),
                ("refresh_token", rt),
                ("client_id", t.client_id.clone()),
            ];
            if let Some(s) = &t.client_secret {
                form.push(("client_secret", s.clone()));
            }
            if !t.resource.is_empty() {
                form.push(("resource", t.resource.clone()));
            }
            if let Ok(r) = reqwest::Client::new()
                .post(&t.token_endpoint)
                .form(&form)
                .send()
                .await
            {
                if let Ok(v) = r.json::<Value>().await {
                    if let Some(at) = v["access_token"].as_str() {
                        t.access_token = at.into();
                        if let Some(nr) = v["refresh_token"].as_str() {
                            t.refresh_token = Some(nr.into());
                        }
                        t.expires_at = v["expires_in"].as_i64().map(|e| now + e);
                        let _ = save_token(name, &t);
                        crate::logging::log("oauth", json!({"server": name, "event": "refresh"}));
                    }
                }
            }
        }
    }
    Some(t.access_token)
}

fn origin(url: &str) -> String {
    let re = regex::Regex::new(r"^(https?://[^/]+)").unwrap();
    re.captures(url)
        .map(|c| c[1].to_string())
        .unwrap_or_else(|| url.to_string())
}

fn b64url(b: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b)
}

/// Fluxo OAuth 2.1 completo para um servidor MCP.
pub async fn login(name: &str, server_url: &str) -> Result<()> {
    let c = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()?;
    // 1. metadados do recurso protegido (via WWW-Authenticate ou .well-known)
    let mut as_url = origin(server_url);
    let probe = c
        .post(server_url)
        .header("Accept", "application/json, text/event-stream")
        .json(&json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"iam","version":"1"}}}))
        .send()
        .await;
    let mut rm_url = format!(
        "{}/.well-known/oauth-protected-resource",
        origin(server_url)
    );
    if let Ok(r) = &probe {
        if let Some(h) = r
            .headers()
            .get("www-authenticate")
            .and_then(|h| h.to_str().ok())
        {
            if let Some(cap) = regex::Regex::new(r#"resource_metadata="([^"]+)""#)
                .unwrap()
                .captures(h)
            {
                rm_url = cap[1].to_string();
            }
        }
        if r.status().is_success() {
            println!("{name} não exige login.");
            return Ok(());
        }
    }
    if let Ok(r) = c.get(&rm_url).send().await {
        if let Ok(v) = r.json::<Value>().await {
            if let Some(a) = v["authorization_servers"]
                .as_array()
                .and_then(|a| a.first())
                .and_then(|x| x.as_str())
            {
                as_url = a.trim_end_matches('/').to_string();
            }
        }
    }
    // 2. metadados do servidor de autorização
    let mut meta = Value::Null;
    for wk in [
        format!("{}/.well-known/oauth-authorization-server", origin(&as_url)),
        format!("{as_url}/.well-known/oauth-authorization-server"),
        format!("{as_url}/.well-known/openid-configuration"),
    ] {
        if let Ok(r) = c.get(&wk).send().await {
            if r.status().is_success() {
                if let Ok(v) = r.json::<Value>().await {
                    if v.get("authorization_endpoint").is_some() {
                        meta = v;
                        break;
                    }
                }
            }
        }
    }
    let auth_ep = meta["authorization_endpoint"]
        .as_str()
        .map(String::from)
        .unwrap_or_else(|| format!("{}/authorize", origin(&as_url)));
    let token_ep = meta["token_endpoint"]
        .as_str()
        .map(String::from)
        .unwrap_or_else(|| format!("{}/token", origin(&as_url)));
    // 3. callback local
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();
    let redirect = format!("http://127.0.0.1:{port}/callback");
    // 4. registro dinâmico de cliente
    let reg_ep = meta["registration_endpoint"].as_str().map(String::from);
    let (client_id, client_secret) = match reg_ep {
        Some(ep) => {
            let v: Value = c
                .post(&ep)
                .json(&json!({
                    "client_name": "IAM (harness local)",
                    "redirect_uris": [redirect],
                    "grant_types": ["authorization_code", "refresh_token"],
                    "response_types": ["code"],
                    "token_endpoint_auth_method": "none"
                }))
                .send()
                .await?
                .json()
                .await?;
            (
                v["client_id"].as_str().ok_or_else(|| anyhow!("registro de cliente falhou: {v}"))?.to_string(),
                v["client_secret"].as_str().map(String::from),
            )
        }
        None => bail!("{name} não suporta registro dinâmico de cliente; configure um token com `iam mcp add {name} --url {server_url} --header \"Authorization: Bearer <token>\"`"),
    };
    // 5. PKCE + navegador
    let verifier: String = {
        use rand::Rng;
        let mut rng = rand::thread_rng();
        (0..64)
            .map(|_| {
                b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-._~"
                    [rng.gen_range(0..66)] as char
            })
            .collect()
    };
    let challenge = b64url(&sha2::Sha256::digest(verifier.as_bytes()));
    let state = uuid::Uuid::new_v4().simple().to_string();
    let mut url = format!(
        "{auth_ep}?response_type=code&client_id={}&redirect_uri={}&code_challenge={challenge}&code_challenge_method=S256&state={state}&resource={}",
        urlencoding::encode(&client_id),
        urlencoding::encode(&redirect),
        urlencoding::encode(server_url)
    );
    if let Some(sc) = meta["scopes_supported"].as_array() {
        let scopes: Vec<&str> = sc
            .iter()
            .filter_map(|x| x.as_str())
            .filter(|s| !s.contains("admin"))
            .collect();
        if !scopes.is_empty() && scopes.len() <= 12 {
            url.push_str(&format!(
                "&scope={}",
                urlencoding::encode(&scopes.join(" "))
            ));
        }
    }
    println!("Abrindo o navegador para autorizar {name}…\nSe não abrir, acesse:\n{url}");
    let _ = if cfg!(windows) {
        std::process::Command::new("rundll32")
            .args(["url.dll,FileProtocolHandler", &url])
            .spawn()
    } else {
        std::process::Command::new("xdg-open").arg(&url).spawn()
    };
    // 6. espera o callback
    let code = tokio::time::timeout(Duration::from_secs(300), async {
        loop {
            let (mut sock, _) = listener.accept().await?;
            let mut buf = vec![0u8; 8192];
            let n = sock.read(&mut buf).await?;
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            let line = req.lines().next().unwrap_or("").to_string();
            let q = line.split_whitespace().nth(1).unwrap_or("").split_once('?').map(|x| x.1.to_string()).unwrap_or_default();
            let params: std::collections::HashMap<String, String> =
                q.split('&').filter_map(|kv| kv.split_once('=')).map(|(k, v)| (k.to_string(), urlencoding::decode(v).map(|x| x.to_string()).unwrap_or_default())).collect();
            let ok = params.get("state") == Some(&state) && params.contains_key("code");
            let body = if ok { "<h2>IAM conectado ✔</h2><p>Pode fechar esta aba.</p>" } else { "<h2>Falha na autorização</h2>" };
            let _ = sock.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\r\n{body}", body.len()).as_bytes()).await;
            if ok {
                return Ok::<String, anyhow::Error>(params["code"].clone());
            }
            if let Some(e) = params.get("error") {
                bail!("autorização negada: {e}");
            }
        }
    })
    .await
    .map_err(|_| anyhow!("tempo esgotado esperando a autorização"))??;
    // 7. troca do código por token
    let mut form = vec![
        ("grant_type", "authorization_code".to_string()),
        ("code", code),
        ("redirect_uri", redirect),
        ("client_id", client_id.clone()),
        ("code_verifier", verifier),
        ("resource", server_url.to_string()),
    ];
    if let Some(s) = &client_secret {
        form.push(("client_secret", s.clone()));
    }
    let v: Value = c.post(&token_ep).form(&form).send().await?.json().await?;
    let at = v["access_token"]
        .as_str()
        .ok_or_else(|| anyhow!("token não recebido: {v}"))?;
    save_token(
        name,
        &Token {
            access_token: at.into(),
            refresh_token: v["refresh_token"].as_str().map(String::from),
            expires_at: v["expires_in"]
                .as_i64()
                .map(|e| chrono::Utc::now().timestamp() + e),
            client_id,
            client_secret,
            token_endpoint: token_ep,
            resource: server_url.into(),
        },
    )?;
    crate::logging::log("oauth", json!({"server": name, "event": "login"}));
    println!("{} {name} autorizado.", "✓".green());
    Ok(())
}

fn mcp_file() -> PathBuf {
    iam_home().join("mcp.json")
}

pub async fn run(cfg: &Config, cmd: Option<ConnCmd>) -> Result<()> {
    let read = || -> Value {
        std::fs::read_to_string(mcp_file())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or(json!({"mcpServers": {}}))
    };
    let write = |v: &Value| -> Result<()> {
        std::fs::write(mcp_file(), serde_json::to_string_pretty(v)?).context("salvando mcp.json")
    };
    match cmd.unwrap_or(ConnCmd::List) {
        ConnCmd::List => {
            let v = read();
            println!("{}", "Instalados".bold());
            if let Some(m) = v["mcpServers"].as_object() {
                for (k, s) in m {
                    let st = if s["disabled"] == true {
                        "○ desativado".dark_grey().to_string()
                    } else if s.get("url").is_some() {
                        if load_token(k).is_some() {
                            "● conectado".green().to_string()
                        } else {
                            "● ativo (sem login)".yellow().to_string()
                        }
                    } else {
                        "● local".green().to_string()
                    };
                    println!(
                        "  {:<18} {st}  {}",
                        k,
                        s["url"]
                            .as_str()
                            .or(s["command"].as_str())
                            .unwrap_or("")
                            .dark_grey()
                    );
                }
            }
            println!("{}", "\nCatálogo (iam connectors add <nome>)".bold());
            for (n, u, d) in CATALOG {
                println!("  {:<18} {}  {}", n.cyan(), d, u.dark_grey());
            }
            let _ = cfg;
        }
        ConnCmd::Add {
            name_or_url,
            name,
            no_login,
        } => {
            let (n, url) = match CATALOG.iter().find(|c| c.0 == name_or_url) {
                Some(c) => (name.unwrap_or_else(|| c.0.to_string()), c.1.to_string()),
                None if name_or_url.starts_with("http") => {
                    let n = name.unwrap_or_else(|| {
                        origin(&name_or_url)
                            .replace("https://", "")
                            .replace("mcp.", "")
                            .split('.')
                            .next()
                            .unwrap_or("conector")
                            .to_string()
                    });
                    (n, name_or_url.clone())
                }
                None => bail!("'{name_or_url}' não está no catálogo; passe a URL do servidor MCP"),
            };
            let mut v = read();
            let kind = if url.ends_with("/sse") { "sse" } else { "http" };
            v["mcpServers"][&n] = json!({"type": kind, "url": url});
            write(&v)?;
            println!("adicionado: {n} ({url})");
            if !no_login {
                login(&n, &url).await?;
            }
        }
        ConnCmd::Login { name } => {
            let v = read();
            let url = v["mcpServers"][&name]["url"]
                .as_str()
                .map(String::from)
                .or_else(|| {
                    CATALOG
                        .iter()
                        .find(|c| c.0 == name)
                        .map(|c| c.1.to_string())
                })
                .ok_or_else(|| anyhow!("conector {name} não encontrado"))?;
            login(&name, &url).await?;
        }
        ConnCmd::Logout { name } => {
            let _ = std::fs::remove_file(token_path(&name));
            println!("token de {name} apagado");
        }
        ConnCmd::Remove { name } => {
            let mut v = read();
            v["mcpServers"].as_object_mut().map(|m| m.remove(&name));
            write(&v)?;
            let _ = std::fs::remove_file(token_path(&name));
            println!("removido: {name}");
        }
    }
    Ok(())
}
