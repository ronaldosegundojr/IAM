//! Link entre dispositivos.
//!
//! 1. LM Link (LM Studio): os modelos de máquinas ligadas pelo LM Link já aparecem em localhost:1234,
//!    então o provedor `lmstudio` os enxerga automaticamente. `iam link lms ...` repassa para `lms link ...`.
//! 2. IAM Link (nativo): `iam link serve` expõe os modelos desta máquina (LM Studio, Ollama, llama.cpp e
//!    GGUFs do catálogo) numa API compatível com OpenAI protegida por token. Outras máquinas adicionam este
//!    dispositivo com `iam link add` e passam a usar os modelos remotos como se fossem locais.
//!    Feito para rodar sobre Tailscale/Headscale (criptografia ponta a ponta da própria tailnet) ou LAN.

use crate::config::Config;
use crate::llm::{Endpoint, Router};
use anyhow::Result;
use axum::body::Body;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::Json;
use serde_json::{json, Value};
use std::sync::Arc;

#[derive(Clone)]
pub struct LinkState {
    pub router: Router,
    pub token: Option<String>,
    pub device: String,
}

pub fn device_name(cfg: &Config) -> String {
    cfg.link.device_name.clone().unwrap_or_else(|| {
        std::env::var("COMPUTERNAME")
            .or_else(|_| std::env::var("HOSTNAME"))
            .unwrap_or_else(|_| {
                std::fs::read_to_string("/etc/hostname")
                    .map(|s| s.trim().to_string())
                    .unwrap_or_else(|_| "este-pc".into())
            })
    })
}

/// Roteador que só enxerga provedores locais (evita loops entre peers).
pub fn local_router(cfg: &Config) -> Router {
    let mut c = cfg.clone();
    c.link.peers.clear();
    let mut r = Router::from_config(&c);
    r.endpoints.retain(|e| e.is_local());
    r
}

fn authorized(st: &LinkState, h: &HeaderMap) -> bool {
    match &st.token {
        None => true,
        Some(t) => h
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .map(|v| v.trim_start_matches("Bearer ").trim() == t)
            .unwrap_or(false),
    }
}

pub fn routes(st: LinkState) -> axum::Router {
    axum::Router::new()
        .route("/v1/models", get(models))
        .route("/v1/chat/completions", post(chat))
        .route("/link/info", get(info))
        .with_state(Arc::new(st))
}

async fn info(State(st): State<Arc<LinkState>>, h: HeaderMap) -> Response {
    if !authorized(&st, &h) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    Json(json!({"device": st.device, "app": "iam", "version": env!("CARGO_PKG_VERSION")}))
        .into_response()
}

async fn models(State(st): State<Arc<LinkState>>, h: HeaderMap) -> Response {
    if !authorized(&st, &h) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let mut data = vec![];
    for (_, r) in st.router.list_all().await {
        for m in r.unwrap_or_default() {
            data.push(json!({"id": m.id, "object": "model", "provider": m.provider, "device": st.device, "loaded": m.loaded, "type": m.kind, "context": m.context}));
        }
    }
    for g in crate::gguf::scan(&st.router.cfg) {
        data.push(json!({"id": g.id, "object": "model", "provider": "gguf", "device": st.device, "loaded": false, "type": "llm", "context": g.meta.context_length}));
    }
    Json(json!({"object": "list", "data": data})).into_response()
}

async fn chat(State(st): State<Arc<LinkState>>, h: HeaderMap, Json(body): Json<Value>) -> Response {
    if !authorized(&st, &h) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let spec = body["model"].as_str().unwrap_or("").to_string();
    let (ep, model): (Endpoint, String) = match st.router.resolve(&spec).await {
        Ok(x) => x,
        Err(e) => {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({"error": {"message": e.to_string()}})),
            )
                .into_response()
        }
    };
    if ep.kind == "anthropic" {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": {"message": "o IAM Link compartilha apenas modelos locais"}})),
        )
            .into_response();
    }
    let mut body = body;
    body["model"] = json!(model);
    let mut rb = reqwest::Client::new()
        .post(format!(
            "{}/chat/completions",
            ep.base_url.trim_end_matches('/')
        ))
        .json(&body);
    if let Some(k) = &ep.api_key {
        rb = rb.bearer_auth(k);
    }
    match rb.send().await {
        Ok(r) => {
            let status =
                StatusCode::from_u16(r.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
            let ct = r
                .headers()
                .get("content-type")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("application/json")
                .to_string();
            Response::builder()
                .status(status)
                .header("content-type", ct)
                .body(Body::from_stream(r.bytes_stream()))
                .unwrap()
        }
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            Json(json!({"error": {"message": e.to_string()}})),
        )
            .into_response(),
    }
}

pub fn new_token() -> String {
    format!(
        "iam_{}{}",
        uuid::Uuid::new_v4().simple(),
        &uuid::Uuid::new_v4().simple().to_string()[..8]
    )
}

pub async fn serve(cfg: &mut Config) -> Result<()> {
    if cfg.link.token.is_none() {
        cfg.link.token = Some(new_token());
        cfg.save()?;
        println!(
            "Token do IAM Link gerado e salvo em {}",
            Config::path().display()
        );
    }
    let st = LinkState {
        router: local_router(cfg),
        token: cfg.link.token.clone(),
        device: device_name(cfg),
    };
    let listener = tokio::net::TcpListener::bind(&cfg.link.listen).await?;
    println!(
        "IAM Link ativo em http://{} (dispositivo: {})",
        cfg.link.listen, st.device
    );
    println!(
        "Em outra máquina: iam link add {} http://<ip-ou-nome-tailscale>:{} --token {}",
        st.device,
        cfg.link.listen.rsplit(':').next().unwrap_or("7420"),
        cfg.link.token.as_deref().unwrap_or("")
    );
    axum::serve(listener, routes(st)).await?;
    Ok(())
}

/// Status: LM Link (via lms) + peers do IAM Link.
pub async fn status(cfg: &Config) -> Result<()> {
    println!("== LM Link (LM Studio) ==");
    match which::which("lms") {
        Ok(lms) => {
            let o = tokio::process::Command::new(lms).args(["link", "status"]).output().await?;
            print!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
            println!("(modelos remotos do LM Link aparecem no provedor 'lmstudio' em `iam models`)");
        }
        Err(_) => println!("CLI `lms` não encontrada. Instale o LM Studio e rode `lms` uma vez para registrar no PATH."),
    }
    println!("\n== IAM Link ==");
    println!(
        "Este dispositivo: {} | escuta: {}",
        device_name(cfg),
        cfg.link.listen
    );
    if cfg.link.peers.is_empty() {
        println!("Nenhum peer. Adicione com: iam link add <nome> <url> --token <token>");
    }
    let router = Router::from_config(cfg);
    for (name, r) in router.list_all().await {
        if !name.starts_with("link:") {
            continue;
        }
        match r {
            Ok(ms) => println!("● {name}: online, {} modelos", ms.len()),
            Err(e) => println!("○ {name}: offline ({e})"),
        }
    }
    if let Some(p) = &cfg.link.preferred_device {
        println!("Dispositivo preferido: {p}");
    }
    Ok(())
}

pub async fn lms_passthrough(args: &[String]) -> Result<()> {
    let lms = which::which("lms")
        .map_err(|_| anyhow::anyhow!("CLI `lms` não encontrada (vem com o LM Studio)"))?;
    let st = tokio::process::Command::new(lms)
        .arg("link")
        .args(args)
        .status()
        .await?;
    if !st.success() {
        anyhow::bail!("lms link terminou com {st}");
    }
    Ok(())
}
