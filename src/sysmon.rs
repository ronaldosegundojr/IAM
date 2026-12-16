//! Memória do sistema (RAM), GPU (VRAM via nvidia-smi / rocm-smi) e estimativa de memória de modelos.

use serde::Serialize;

#[derive(Debug, Clone, Serialize, Default)]
pub struct Gpu {
    pub name: String,
    pub total_mb: u64,
    pub used_mb: u64,
    pub free_mb: u64,
    pub util_pct: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct SystemInfo {
    pub ram_total_mb: u64,
    pub ram_used_mb: u64,
    pub ram_available_mb: u64,
    pub swap_total_mb: u64,
    pub swap_used_mb: u64,
    pub cpu_name: String,
    pub cpu_cores: usize,
    pub cpu_usage_pct: f32,
    pub gpus: Vec<Gpu>,
    pub iam_process_mb: u64,
    pub llama_server_mb: u64,
}

impl SystemInfo {
    pub fn vram_free_mb(&self) -> u64 {
        self.gpus.iter().map(|g| g.free_mb).sum()
    }
    #[allow(dead_code)]
    pub fn vram_total_mb(&self) -> u64 {
        self.gpus.iter().map(|g| g.total_mb).sum()
    }
}

async fn nvidia() -> Vec<Gpu> {
    let Ok(o) = tokio::process::Command::new("nvidia-smi")
        .args([
            "--query-gpu=name,memory.total,memory.used,memory.free,utilization.gpu",
            "--format=csv,noheader,nounits",
        ])
        .output()
        .await
    else {
        return vec![];
    };
    String::from_utf8_lossy(&o.stdout)
        .lines()
        .filter_map(|l| {
            let p: Vec<&str> = l.split(',').map(|x| x.trim()).collect();
            (p.len() >= 4).then(|| Gpu {
                name: p[0].into(),
                total_mb: p[1].parse().unwrap_or(0),
                used_mb: p[2].parse().unwrap_or(0),
                free_mb: p[3].parse().unwrap_or(0),
                util_pct: p.get(4).and_then(|x| x.parse().ok()),
            })
        })
        .collect()
}

async fn amd() -> Vec<Gpu> {
    let Ok(o) = tokio::process::Command::new("rocm-smi")
        .args(["--showmeminfo", "vram", "--json"])
        .output()
        .await
    else {
        return vec![];
    };
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap_or_default();
    v.as_object()
        .map(|m| {
            m.iter()
                .filter(|(k, _)| k.starts_with("card"))
                .map(|(k, c)| {
                    let t = c["VRAM Total Memory (B)"]
                        .as_str()
                        .and_then(|x| x.parse::<u64>().ok())
                        .unwrap_or(0)
                        / 1_048_576;
                    let u = c["VRAM Total Used Memory (B)"]
                        .as_str()
                        .and_then(|x| x.parse::<u64>().ok())
                        .unwrap_or(0)
                        / 1_048_576;
                    Gpu {
                        name: k.clone(),
                        total_mb: t,
                        used_mb: u,
                        free_mb: t.saturating_sub(u),
                        util_pct: None,
                    }
                })
                .collect()
        })
        .unwrap_or_default()
}

pub async fn snapshot() -> SystemInfo {
    use sysinfo::{ProcessesToUpdate, System};
    let mut s = System::new();
    s.refresh_memory();
    s.refresh_cpu_usage();
    tokio::time::sleep(sysinfo::MINIMUM_CPU_UPDATE_INTERVAL).await;
    s.refresh_cpu_usage();
    s.refresh_processes(ProcessesToUpdate::All, true);
    let me = sysinfo::get_current_pid()
        .ok()
        .and_then(|p| s.process(p))
        .map(|p| p.memory() / 1_048_576)
        .unwrap_or(0);
    let llama: u64 = s
        .processes()
        .values()
        .filter(|p| p.name().to_string_lossy().starts_with("llama-server"))
        .map(|p| p.memory() / 1_048_576)
        .sum();
    let mut gpus = nvidia().await;
    if gpus.is_empty() {
        gpus = amd().await;
    }
    SystemInfo {
        ram_total_mb: s.total_memory() / 1_048_576,
        ram_used_mb: s.used_memory() / 1_048_576,
        ram_available_mb: s.available_memory() / 1_048_576,
        swap_total_mb: s.total_swap() / 1_048_576,
        swap_used_mb: s.used_swap() / 1_048_576,
        cpu_name: s
            .cpus()
            .first()
            .map(|c| c.brand().trim().to_string())
            .unwrap_or_default(),
        cpu_cores: s.cpus().len(),
        cpu_usage_pct: s.global_cpu_usage(),
        gpus,
        iam_process_mb: me,
        llama_server_mb: llama,
    }
}

pub fn gb(mb: u64) -> String {
    format!("{:.1} GB", mb as f64 / 1024.0)
}

/// Estimativa de memória para rodar um GGUF com `ctx` tokens de contexto (pesos + KV cache f16 + ~5% de overhead).
pub fn estimate_gguf_mb(m: &crate::gguf::GgufModel, ctx: usize) -> (u64, u64) {
    // o PLE (per_layer_token_embd) fica mapeado no disco: não conta como memória residente
    let weights = m.size.saturating_sub(m.meta.ple_bytes) / 1_048_576
        + m.mmproj
            .as_ref()
            .and_then(|p| std::fs::metadata(p).ok())
            .map(|x| x.len() / 1_048_576)
            .unwrap_or(0);
    let kv = m
        .meta
        .kv_bytes(ctx as u64)
        .map(|b| b / 1_048_576)
        .unwrap_or(weights / 10);
    (weights, kv + weights / 20)
}

/// Estimativa de quanto vai para a VRAM e quanto fica na RAM, em MB.
/// gpu_layers: N camadas na GPU (as últimas), >= block_count = todas; cpu_moe: camadas com experts na RAM
/// (as primeiras), -1 = todas. Aproximação: ~8% do arquivo fora das camadas (embeddings/saída) e, em MoE,
/// ~85% de cada camada são experts.
pub fn estimate_split_mb(
    m: &crate::gguf::GgufModel,
    ctx: usize,
    gpu_layers: i32,
    cpu_moe: i32,
) -> (u64, u64) {
    let (w_all, kv) = estimate_gguf_mb(m, ctx);
    let core = m.size.saturating_sub(m.meta.ple_bytes) / 1_048_576;
    let mm = w_all.saturating_sub(core);
    let w = core as f64;
    let blocks = m.meta.block_count.unwrap_or(32).max(1) as f64;
    let ngl = if gpu_layers < 0 { blocks } else { (gpu_layers as f64).min(blocks) };
    let moe = m.meta.expert_count.unwrap_or(0) > 1;
    let per_layer = w * 0.92 / blocks;
    let expert_share = if moe { 0.85 } else { 0.0 };
    let cmoe = if cpu_moe < 0 { blocks } else { (cpu_moe as f64).min(blocks) };
    // camadas na GPU são as últimas; experts na CPU são das primeiras
    let overlap = (cmoe - (blocks - ngl)).max(0.0);
    let mut gpu = per_layer * ngl - per_layer * expert_share * overlap;
    if ngl >= blocks {
        gpu += w * 0.04; // camada de saída
    }
    let kv_gpu = kv as f64 * ngl / blocks;
    gpu += kv_gpu + if ngl > 0.0 { mm as f64 } else { 0.0 };
    let total = w + kv as f64 + mm as f64;
    let gpu = gpu.max(0.0).min(total);
    (gpu as u64, (total - gpu) as u64)
}

pub async fn print() {
    use crate::color::Stylize;
    let s = snapshot().await;
    let pct = |u: u64, t: u64| if t > 0 { u * 100 / t } else { 0 };
    println!("{}", "Sistema".bold());
    println!(
        "  CPU   {} ({} núcleos) · uso {:.0}%",
        s.cpu_name, s.cpu_cores, s.cpu_usage_pct
    );
    println!(
        "  RAM   {} usados de {} ({}%) · {} disponíveis",
        gb(s.ram_used_mb),
        gb(s.ram_total_mb),
        pct(s.ram_used_mb, s.ram_total_mb),
        gb(s.ram_available_mb).green()
    );
    if s.swap_total_mb > 0 {
        println!("  Swap  {} de {}", gb(s.swap_used_mb), gb(s.swap_total_mb));
    }
    if s.gpus.is_empty() {
        println!(
            "  GPU   {}",
            "não detectada (nvidia-smi/rocm-smi ausentes)".dark_grey()
        );
    }
    for g in &s.gpus {
        println!(
            "  GPU   {} · VRAM {} usados de {} ({}%) · {} livres{}",
            g.name,
            gb(g.used_mb),
            gb(g.total_mb),
            pct(g.used_mb, g.total_mb),
            gb(g.free_mb).green(),
            g.util_pct
                .map(|u| format!(" · uso {u}%"))
                .unwrap_or_default()
        );
    }
    println!(
        "  IAM   {} · llama-server {}",
        gb(s.iam_process_mb),
        gb(s.llama_server_mb)
    );
}
