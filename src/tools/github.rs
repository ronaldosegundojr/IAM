//! Conector GitHub (REST API). Token: github.token no config, $GITHUB_TOKEN/$GH_TOKEN ou `gh auth token`.

use super::{arg_str, Category, Tool, ToolCtx};
use crate::types::{truncate, ToolSpec};
use anyhow::{anyhow, bail, Result};
use async_trait::async_trait;
use serde_json::{json, Value};

pub struct Github;

pub fn is_mutating(a: &Value) -> bool {
    match a["action"].as_str().unwrap_or("") {
        "create_issue" | "comment" | "create_pr" | "create_repo" | "clone" => true,
        "api" => a["method"]
            .as_str()
            .map(|m| !m.eq_ignore_ascii_case("GET"))
            .unwrap_or(false),
        _ => false,
    }
}

async fn token(ctx: &ToolCtx) -> Option<String> {
    if let Some(t) = crate::config::resolve_key(&ctx.cfg.github.token) {
        return Some(t);
    }
    let out = tokio::process::Command::new("gh")
        .args(["auth", "token"])
        .output()
        .await
        .ok()?;
    let t = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!t.is_empty()).then_some(t)
}

async fn api(ctx: &ToolCtx, method: &str, path: &str, body: Option<Value>) -> Result<Value> {
    let url = if path.starts_with("http") {
        path.to_string()
    } else {
        format!("https://api.github.com/{}", path.trim_start_matches('/'))
    };
    let c = reqwest::Client::new();
    let mut rb = c
        .request(method.parse()?, &url)
        .header("User-Agent", "iam-harness")
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28");
    if let Some(t) = token(ctx).await {
        rb = rb.bearer_auth(t);
    }
    if let Some(b) = body {
        rb = rb.json(&b);
    }
    let r = rb.send().await?;
    let st = r.status();
    let v: Value = r.json().await.unwrap_or(Value::Null);
    if !st.is_success() {
        bail!(
            "GitHub HTTP {st}: {}",
            v["message"].as_str().unwrap_or(&v.to_string())
        );
    }
    Ok(v)
}

fn summarize_list(v: &Value, f: impl Fn(&Value) -> String) -> String {
    let items = v
        .as_array()
        .cloned()
        .or_else(|| v["items"].as_array().cloned())
        .unwrap_or_default();
    if items.is_empty() {
        return "(nenhum)".into();
    }
    items.iter().map(f).collect::<Vec<_>>().join("\n")
}

#[async_trait]
impl Tool for Github {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "github".into(),
            description: "Acessa o GitHub do usuário. Ações: whoami, list_repos{owner?}, get_repo{repo}, search_repos{query}, \
                search_code{query}, get_file{repo,path,ref?}, list_issues{repo,state?}, get_issue{repo,number}, \
                create_issue{repo,title,body}, comment{repo,number,body}, list_prs{repo,state?}, \
                create_pr{repo,head,base,title,body}, create_repo{name,private?,description?}, clone{repo,dir?}, \
                api{method,path,body?} (qualquer endpoint REST). repo no formato dono/nome."
                .into(),
            parameters: json!({"type":"object","properties":{
                "action":{"type":"string"},"repo":{"type":"string"},"owner":{"type":"string"},
                "query":{"type":"string"},"path":{"type":"string"},"ref":{"type":"string"},
                "number":{"type":"integer"},"state":{"type":"string"},"title":{"type":"string"},
                "body":{},"head":{"type":"string"},"base":{"type":"string"},"name":{"type":"string"},
                "private":{"type":"boolean"},"description":{"type":"string"},"dir":{"type":"string"},
                "method":{"type":"string"}
            },"required":["action"]}),
        }
    }
    fn category(&self) -> Category {
        Category::Exec
    }
    fn subject(&self, a: &Value) -> String {
        format!(
            "{} {}",
            a["action"].as_str().unwrap_or(""),
            a["repo"]
                .as_str()
                .or(a["name"].as_str())
                .or(a["path"].as_str())
                .unwrap_or("")
        )
    }
    async fn run(&self, a: Value, ctx: &ToolCtx) -> Result<String> {
        let act = arg_str(&a, "action")?;
        let repo = || {
            a["repo"]
                .as_str()
                .ok_or_else(|| anyhow!("repo obrigatório (dono/nome)"))
        };
        let out = match act {
            "whoami" => {
                let v = api(ctx, "GET", "user", None).await?;
                format!(
                    "{} ({}) — {} repositórios públicos",
                    v["login"], v["name"], v["public_repos"]
                )
            }
            "list_repos" => {
                let path = match a["owner"].as_str() {
                    Some(o) => format!("users/{o}/repos?per_page=100&sort=updated"),
                    None => "user/repos?per_page=100&sort=updated".into(),
                };
                summarize_list(&api(ctx, "GET", &path, None).await?, |r| {
                    format!(
                        "{}{} — {}",
                        r["full_name"].as_str().unwrap_or(""),
                        if r["private"] == true {
                            " (privado)"
                        } else {
                            ""
                        },
                        r["description"].as_str().unwrap_or("")
                    )
                })
            }
            "get_repo" => {
                let v = api(ctx, "GET", &format!("repos/{}", repo()?), None).await?;
                format!(
                    "{}\n{}\n⭐ {} | branch padrão: {} | linguagem: {} | atualizado: {}\n{}",
                    v["full_name"],
                    v["description"],
                    v["stargazers_count"],
                    v["default_branch"],
                    v["language"],
                    v["pushed_at"],
                    v["html_url"]
                )
            }
            "search_repos" => summarize_list(
                &api(
                    ctx,
                    "GET",
                    &format!(
                        "search/repositories?q={}&per_page=20",
                        urlencoding::encode(arg_str(&a, "query")?)
                    ),
                    None,
                )
                .await?,
                |r| {
                    format!(
                        "{} ⭐{} — {}",
                        r["full_name"].as_str().unwrap_or(""),
                        r["stargazers_count"],
                        r["description"].as_str().unwrap_or("")
                    )
                },
            ),
            "search_code" => summarize_list(
                &api(
                    ctx,
                    "GET",
                    &format!(
                        "search/code?q={}&per_page=20",
                        urlencoding::encode(arg_str(&a, "query")?)
                    ),
                    None,
                )
                .await?,
                |r| {
                    format!(
                        "{}: {}",
                        r["repository"]["full_name"].as_str().unwrap_or(""),
                        r["path"].as_str().unwrap_or("")
                    )
                },
            ),
            "get_file" => {
                let mut p = format!("repos/{}/contents/{}", repo()?, arg_str(&a, "path")?);
                if let Some(r) = a["ref"].as_str() {
                    p.push_str(&format!("?ref={r}"));
                }
                let v = api(ctx, "GET", &p, None).await?;
                if v.is_array() {
                    summarize_list(&v, |f| {
                        format!(
                            "{}{}",
                            f["path"].as_str().unwrap_or(""),
                            if f["type"] == "dir" { "/" } else { "" }
                        )
                    })
                } else {
                    use base64::Engine;
                    let b64: String = v["content"]
                        .as_str()
                        .unwrap_or("")
                        .chars()
                        .filter(|c| !c.is_whitespace())
                        .collect();
                    let bytes = base64::engine::general_purpose::STANDARD.decode(b64)?;
                    truncate(&String::from_utf8_lossy(&bytes), 40000)
                }
            }
            "list_issues" => summarize_list(
                &api(
                    ctx,
                    "GET",
                    &format!(
                        "repos/{}/issues?state={}&per_page=50",
                        repo()?,
                        a["state"].as_str().unwrap_or("open")
                    ),
                    None,
                )
                .await?,
                |i| {
                    format!(
                        "#{} [{}]{} {}",
                        i["number"],
                        i["state"].as_str().unwrap_or(""),
                        if i.get("pull_request").is_some() {
                            " (PR)"
                        } else {
                            ""
                        },
                        i["title"].as_str().unwrap_or("")
                    )
                },
            ),
            "get_issue" => {
                let n = a["number"]
                    .as_u64()
                    .ok_or_else(|| anyhow!("number obrigatório"))?;
                let v = api(ctx, "GET", &format!("repos/{}/issues/{n}", repo()?), None).await?;
                let cs = api(
                    ctx,
                    "GET",
                    &format!("repos/{}/issues/{n}/comments", repo()?),
                    None,
                )
                .await?;
                format!(
                    "#{n} {}\npor {} — {}\n\n{}\n\n--- comentários ---\n{}",
                    v["title"].as_str().unwrap_or(""),
                    v["user"]["login"].as_str().unwrap_or(""),
                    v["state"].as_str().unwrap_or(""),
                    v["body"].as_str().unwrap_or(""),
                    summarize_list(&cs, |c| format!(
                        "{}: {}",
                        c["user"]["login"].as_str().unwrap_or(""),
                        c["body"].as_str().unwrap_or("")
                    ))
                )
            }
            "create_issue" => {
                let v = api(
                    ctx,
                    "POST",
                    &format!("repos/{}/issues", repo()?),
                    Some(json!({"title": arg_str(&a, "title")?, "body": a["body"]})),
                )
                .await?;
                format!("Issue criada: {}", v["html_url"])
            }
            "comment" => {
                let n = a["number"]
                    .as_u64()
                    .ok_or_else(|| anyhow!("number obrigatório"))?;
                let v = api(
                    ctx,
                    "POST",
                    &format!("repos/{}/issues/{n}/comments", repo()?),
                    Some(json!({"body": a["body"]})),
                )
                .await?;
                format!("Comentário publicado: {}", v["html_url"])
            }
            "list_prs" => summarize_list(
                &api(
                    ctx,
                    "GET",
                    &format!(
                        "repos/{}/pulls?state={}&per_page=50",
                        repo()?,
                        a["state"].as_str().unwrap_or("open")
                    ),
                    None,
                )
                .await?,
                |p| {
                    format!(
                        "#{} {} ({} → {})",
                        p["number"],
                        p["title"].as_str().unwrap_or(""),
                        p["head"]["ref"].as_str().unwrap_or(""),
                        p["base"]["ref"].as_str().unwrap_or("")
                    )
                },
            ),
            "create_pr" => {
                let v = api(
                    ctx,
                    "POST",
                    &format!("repos/{}/pulls", repo()?),
                    Some(json!({"title": arg_str(&a, "title")?, "head": arg_str(&a, "head")?, "base": a["base"].as_str().unwrap_or("main"), "body": a["body"]})),
                )
                .await?;
                format!("PR criado: {}", v["html_url"])
            }
            "create_repo" => {
                let v = api(
                    ctx,
                    "POST",
                    "user/repos",
                    Some(json!({"name": arg_str(&a, "name")?, "private": a["private"].as_bool().unwrap_or(true), "description": a["description"]})),
                )
                .await?;
                format!(
                    "Repositório criado: {} ({})",
                    v["full_name"], v["clone_url"]
                )
            }
            "clone" => {
                let r = repo()?;
                let dir = a["dir"]
                    .as_str()
                    .map(|d| ctx.resolve(d))
                    .unwrap_or_else(|| ctx.cwd.join(r.rsplit('/').next().unwrap_or(r)));
                let url = format!("https://github.com/{r}.git");
                let o = tokio::process::Command::new("git")
                    .arg("clone")
                    .arg(&url)
                    .arg(&dir)
                    .output()
                    .await?;
                format!(
                    "{}{}",
                    String::from_utf8_lossy(&o.stdout),
                    String::from_utf8_lossy(&o.stderr)
                )
            }
            "api" => {
                let v = api(
                    ctx,
                    a["method"].as_str().unwrap_or("GET"),
                    arg_str(&a, "path")?,
                    a.get("body").cloned().filter(|b| !b.is_null()),
                )
                .await?;
                truncate(&serde_json::to_string_pretty(&v)?, 40000)
            }
            other => bail!("ação desconhecida: {other}"),
        };
        Ok(out)
    }
}
