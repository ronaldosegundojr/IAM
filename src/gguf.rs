//! Catálogo de modelos GGUF locais (pastas do LM Studio, soltos e blobs do Ollama)
//! + gerenciador do llama-server (llama.cpp) para rodá-los sem LM Studio/Ollama abertos.

use crate::config::{iam_home, Config};
use anyhow::{anyhow, bail, Context, Result};
use serde::Serialize;
use std::collections::HashMap;
use std::fs::File;
#[allow(unused_imports)]
use std::io::Write as _;
use std::io::{BufReader, Read, Seek};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Mutex;

#[derive(Debug, Clone, Serialize, serde::Deserialize, Default)]
pub struct GgufMeta {
    pub architecture: Option<String>,
    pub name: Option<String>,
    pub size_label: Option<String>,
    pub file_type: Option<u32>,
    pub context_length: Option<u64>,
    pub has_chat_template: bool,
    pub template_supports_tools: bool,
    /// o chat template tem modo de raciocínio (<think>, enable_thinking, reasoning_content)
    #[serde(default)]
    pub thinking: bool,
    /// camadas de Multi-Token Prediction (nextn_predict_layers)
    #[serde(default)]
    pub mtp_layers: Option<u64>,
    #[serde(default)]
    pub expert_used_count: Option<u64>,
    /// modelo de embeddings (pooling_type definido)
    #[serde(default)]
    pub is_embedding: bool,
    #[serde(default, skip_serializing)]
    pub chat_template: Option<String>,
    /// bytes do embedding por camada (PLE): fica no disco (mmap) e só as linhas usadas são lidas
    #[serde(default)]
    pub ple_bytes: u64,
    pub is_mmproj: bool,
    pub block_count: Option<u64>,
    pub embedding_length: Option<u64>,
    pub head_count: Option<u64>,
    pub head_count_kv: Option<u64>,
    pub key_length: Option<u64>,
    pub expert_count: Option<u64>,
    #[serde(default)]
    pub value_length: Option<u64>,
    #[serde(default)]
    pub key_length_swa: Option<u64>,
    #[serde(default)]
    pub value_length_swa: Option<u64>,
    /// KV heads por camada (quando o modelo varia por camada; 0 = camada sem atenção)
    #[serde(default)]
    pub head_count_kv_layers: Vec<u64>,
    /// true = camada com janela deslizante
    #[serde(default)]
    pub swa_pattern: Vec<bool>,
    #[serde(default)]
    pub sliding_window: Option<u64>,
    /// atenção completa a cada N camadas (híbridos com SSM/atenção linear)
    #[serde(default)]
    pub full_attention_interval: Option<u64>,
}

impl GgufMeta {
    /// Bytes de KV cache (f16) para `ctx` tokens, camada por camada: considera janela deslizante (Gemma, gpt-oss),
    /// híbridos com atenção a cada N camadas (Qwen3.5/3.6, Qwen3-Next) e KV por camada (Kimi-Linear, Gemma 4).
    pub fn kv_bytes(&self, ctx: u64) -> Option<u64> {
        let layers = self.block_count?;
        let heads = self.head_count?.max(1);
        let k_full = self
            .key_length
            .or_else(|| self.embedding_length.map(|e| e / heads))?;
        let v_full = self.value_length.unwrap_or(k_full);
        let (k_swa, v_swa) = (
            self.key_length_swa.unwrap_or(k_full),
            self.value_length_swa.unwrap_or(v_full),
        );
        let default_kv = self.head_count_kv.unwrap_or(heads);
        let mut total = 0u64;
        for i in 0..layers as usize {
            let kv = self
                .head_count_kv_layers
                .get(i)
                .copied()
                .unwrap_or(default_kv);
            if kv == 0 {
                continue; // camada sem KV (linear/SSM)
            }
            if let Some(n) = self.full_attention_interval.filter(|n| *n > 1) {
                if (i as u64 + 1) % n != 0 {
                    continue; // camada SSM no híbrido: estado fixo, sem KV
                }
            }
            let is_swa = match (self.swa_pattern.get(i), self.sliding_window) {
                (Some(p), Some(_)) => *p,
                (None, Some(_)) => i % 2 == 0, // sem padrão explícito: alterna (gpt-oss)
                _ => false,
            };
            let (k, v, toks) = if is_swa {
                (k_swa, v_swa, ctx.min(self.sliding_window.unwrap_or(ctx)))
            } else {
                (k_full, v_full, ctx)
            };
            total += kv * (k + v) * 2 * toks;
        }
        Some(total)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct GgufModel {
    /// id usado no IAM: "gguf:publisher/repo/arquivo" ou "gguf:ollama/nome:tag"
    pub id: String,
    pub path: PathBuf,
    pub size: u64,
    pub source: String,
    pub mmproj: Option<PathBuf>,
    pub meta: GgufMeta,
}

impl GgufModel {
    pub fn quant(&self) -> String {
        let f = self
            .path
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        let re = regex::Regex::new(
            r"(?i)(IQ\d_[A-Z]+|Q\d_K_[SML]|Q\d_K|Q\d_\d|Q\d|BF16|F16|F32|MXFP4|UD-Q\d_K_[SML])",
        )
        .unwrap();
        re.find(&f)
            .map(|m| m.as_str().to_uppercase())
            .unwrap_or_else(|| file_type_name(self.meta.file_type))
    }
}

fn file_type_name(ft: Option<u32>) -> String {
    const NAMES: &[(u32, &str)] = &[
        (0, "F32"),
        (1, "F16"),
        (2, "Q4_0"),
        (3, "Q4_1"),
        (7, "Q8_0"),
        (8, "Q5_0"),
        (9, "Q5_1"),
        (10, "Q2_K"),
        (11, "Q3_K_S"),
        (12, "Q3_K_M"),
        (13, "Q3_K_L"),
        (14, "Q4_K_S"),
        (15, "Q4_K_M"),
        (16, "Q5_K_S"),
        (17, "Q5_K_M"),
        (18, "Q6_K"),
        (19, "IQ2_XXS"),
        (20, "IQ2_XS"),
        (21, "Q2_K_S"),
        (22, "IQ3_XS"),
        (23, "IQ3_XXS"),
        (24, "IQ1_S"),
        (25, "IQ4_NL"),
        (26, "IQ3_S"),
        (27, "IQ3_M"),
        (28, "IQ2_S"),
        (29, "IQ2_M"),
        (30, "IQ4_XS"),
        (31, "IQ1_M"),
        (32, "BF16"),
        (36, "TQ1_0"),
        (37, "TQ2_0"),
        (38, "MXFP4"),
    ];
    ft.and_then(|f| {
        NAMES
            .iter()
            .find(|(n, _)| *n == f)
            .map(|(_, s)| s.to_string())
    })
    .unwrap_or_else(|| "?".into())
}

// ---------------- leitor de cabeçalho GGUF ----------------

struct R<T: Read + Seek>(BufReader<T>);

impl<T: Read + Seek> R<T> {
    fn u32(&mut self) -> Result<u32> {
        let mut b = [0; 4];
        self.0.read_exact(&mut b)?;
        Ok(u32::from_le_bytes(b))
    }
    fn u64(&mut self) -> Result<u64> {
        let mut b = [0; 8];
        self.0.read_exact(&mut b)?;
        Ok(u64::from_le_bytes(b))
    }
    fn string(&mut self) -> Result<String> {
        let n = self.u64()?;
        if n > 64 * 1024 * 1024 {
            bail!("string GGUF grande demais");
        }
        let mut b = vec![0; n as usize];
        self.0.read_exact(&mut b)?;
        Ok(String::from_utf8_lossy(&b).to_string())
    }
    fn skip(&mut self, n: i64) -> Result<()> {
        self.0.seek_relative(n)?;
        Ok(())
    }
    fn type_size(t: u32) -> Option<i64> {
        Some(match t {
            0 | 1 | 7 => 1,
            2 | 3 => 2,
            4..=6 => 4,
            10..=12 => 8,
            _ => return None,
        })
    }
    /// Lê um valor escalar como número/string; arrays são pulados.
    fn value(&mut self, t: u32) -> Result<Option<serde_json::Value>> {
        use serde_json::json;
        Ok(match t {
            0 => Some(json!(self.read_n::<1>()?[0])),
            1 => Some(json!(self.read_n::<1>()?[0] as i8)),
            2 => Some(json!(u16::from_le_bytes(self.read_n::<2>()?))),
            3 => Some(json!(i16::from_le_bytes(self.read_n::<2>()?))),
            4 => Some(json!(self.u32()?)),
            5 => Some(json!(self.u32()? as i32)),
            6 => Some(json!(f32::from_le_bytes(self.read_n::<4>()?))),
            7 => Some(json!(self.read_n::<1>()?[0] != 0)),
            8 => Some(json!(self.string()?)),
            9 => {
                let it = self.u32()?;
                let n = self.u64()?;
                if Self::type_size(it).is_some() && n <= 4096 {
                    // listas pequenas (ex.: head_count_kv por camada, sliding_window_pattern) são mantidas
                    let mut arr = Vec::with_capacity(n as usize);
                    for _ in 0..n {
                        arr.push(self.value(it)?.unwrap_or(serde_json::Value::Null));
                    }
                    return Ok(Some(serde_json::Value::Array(arr)));
                } else if let Some(sz) = Self::type_size(it) {
                    self.skip(sz * n as i64)?;
                } else if it == 8 {
                    for _ in 0..n {
                        let l = self.u64()?;
                        self.skip(l as i64)?;
                    }
                } else {
                    for _ in 0..n {
                        self.value(it)?;
                    }
                }
                None
            }
            10 => Some(json!(self.u64()?)),
            11 => Some(json!(self.u64()? as i64)),
            12 => Some(json!(f64::from_le_bytes(self.read_n::<8>()?))),
            _ => bail!("tipo GGUF desconhecido {t}"),
        })
    }
    fn read_n<const N: usize>(&mut self) -> Result<[u8; N]> {
        let mut b = [0; N];
        self.0.read_exact(&mut b)?;
        Ok(b)
    }
}

type MetaCache = HashMap<String, (u64, u64, GgufMeta)>;
static META_CACHE: std::sync::Mutex<Option<MetaCache>> = std::sync::Mutex::new(None);

fn cache_file() -> PathBuf {
    iam_home().join("cache").join("gguf-meta-v4.json")
}

/// Lê metadados com cache (chave: caminho + tamanho + data de modificação), evitando reler cabeçalhos grandes.
pub fn read_meta_cached(path: &Path) -> Result<GgufMeta> {
    let md = std::fs::metadata(path)?;
    let size = md.len();
    let mtime = md
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let key = path.display().to_string();
    {
        let mut g = META_CACHE.lock().unwrap();
        let c = g.get_or_insert_with(|| {
            std::fs::read_to_string(cache_file())
                .ok()
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or_default()
        });
        if let Some((s, t, m)) = c.get(&key) {
            if *s == size && *t == mtime {
                return Ok(m.clone());
            }
        }
    }
    let meta = read_meta(path)?;
    let mut g = META_CACHE.lock().unwrap();
    if let Some(c) = g.as_mut() {
        c.insert(key, (size, mtime, meta.clone()));
        let _ = std::fs::create_dir_all(cache_file().parent().unwrap());
        let _ = std::fs::write(cache_file(), serde_json::to_string(c).unwrap_or_default());
    }
    Ok(meta)
}

pub fn read_meta(path: &Path) -> Result<GgufMeta> {
    let f = File::open(path)?;
    let mut r = R(BufReader::with_capacity(1 << 16, f));
    let mut magic = [0u8; 4];
    r.0.read_exact(&mut magic)?;
    if &magic != b"GGUF" {
        bail!("não é um arquivo GGUF");
    }
    let version = r.u32()?;
    if version < 2 {
        bail!("GGUF v{version} não suportado");
    }
    let n_tensors = r.u64()?;
    let kv = r.u64()?;
    let mut m = GgufMeta::default();
    let mut ctx_by_arch: HashMap<String, u64> = HashMap::new();
    let mut nums: HashMap<String, u64> = HashMap::new();
    let mut arrays: HashMap<String, Vec<serde_json::Value>> = HashMap::new();
    for _ in 0..kv {
        let key = r.string()?;
        let t = r.u32()?;
        let v = r.value(t)?;
        let Some(v) = v else { continue };
        match key.as_str() {
            "general.architecture" => m.architecture = v.as_str().map(String::from),
            "general.name" => m.name = v.as_str().map(String::from),
            "general.size_label" => m.size_label = v.as_str().map(String::from),
            "general.file_type" => m.file_type = v.as_u64().map(|x| x as u32),
            "tokenizer.chat_template" => {
                m.has_chat_template = true;
                let s = v.as_str().unwrap_or_default();
                m.template_supports_tools = s.contains("tools") || s.contains("tool_call");
                m.thinking = s.contains("<think>")
                    || s.contains("enable_thinking")
                    || s.contains("reasoning_content")
                    || s.contains("<|channel|>analysis")
                    || s.contains("thinking");
                m.chat_template = Some(s.to_string());
            }
            k if k.ends_with(".context_length") => {
                if let Some(n) = v.as_u64() {
                    ctx_by_arch.insert(k.trim_end_matches(".context_length").to_string(), n);
                }
            }
            k => {
                if let Some((_, suffix)) = k.split_once('.') {
                    if let Some(n) = v.as_u64() {
                        nums.insert(suffix.to_string(), n);
                    } else if let Some(a) = v.as_array() {
                        arrays.insert(suffix.to_string(), a.clone());
                    }
                }
            }
        }
    }
    // tabela de tensores: tamanho dos que não precisam ficar residentes (PLE, lido sob demanda do disco)
    if n_tensors > 0 && n_tensors < 1_000_000 {
        let align = nums.get("alignment").copied().unwrap_or(32).max(1);
        let file_len = std::fs::metadata(path).map(|x| x.len()).unwrap_or(0);
        let mut infos: Vec<(String, u64)> = Vec::with_capacity(n_tensors as usize);
        let ok = (|| -> Result<()> {
            for _ in 0..n_tensors {
                let name = r.string()?;
                let nd = r.u32()?;
                for _ in 0..nd {
                    r.u64()?;
                }
                let _ty = r.u32()?;
                let off = r.u64()?;
                infos.push((name, off));
            }
            Ok(())
        })();
        if ok.is_ok() {
            let pos = r.0.stream_position().unwrap_or(0);
            let data_start = pos.div_ceil(align) * align;
            let mut offs: Vec<u64> = infos.iter().map(|x| x.1).collect();
            offs.sort();
            let size_of = |off: u64| -> u64 {
                match offs.iter().find(|o| **o > off) {
                    Some(next) => next - off,
                    None => file_len.saturating_sub(data_start + off),
                }
            };
            m.ple_bytes = infos
                .iter()
                .filter(|(n, _)| n.contains("per_layer_token_embd"))
                .map(|(_, o)| size_of(*o))
                .sum();
        }
    }
    m.block_count = nums.get("block_count").copied();
    m.embedding_length = nums.get("embedding_length").copied();
    m.head_count = nums.get("attention.head_count").copied();
    m.head_count_kv = nums.get("attention.head_count_kv").copied();
    m.key_length = nums.get("attention.key_length").copied();
    m.expert_count = nums.get("expert_count").copied();
    m.expert_used_count = nums.get("expert_used_count").copied();
    m.mtp_layers = nums.get("nextn_predict_layers").copied().filter(|n| *n > 0);
    m.is_embedding = nums.contains_key("pooling_type");
    m.value_length = nums.get("attention.value_length").copied();
    m.key_length_swa = nums.get("attention.key_length_swa").copied();
    m.value_length_swa = nums.get("attention.value_length_swa").copied();
    m.sliding_window = nums.get("attention.sliding_window").copied();
    m.full_attention_interval = nums.get("full_attention_interval").copied();
    if let Some(a) = arrays.get("attention.head_count_kv") {
        m.head_count_kv_layers = a.iter().map(|x| x.as_u64().unwrap_or(0)).collect();
        if m.head_count_kv.is_none() {
            m.head_count_kv = m.head_count_kv_layers.iter().copied().max();
        }
    }
    if let Some(a) = arrays.get("attention.sliding_window_pattern") {
        m.swa_pattern = a.iter().map(|x| x.as_bool().unwrap_or(false)).collect();
    }
    if let Some(a) = &m.architecture {
        m.context_length = ctx_by_arch.get(a).copied();
        m.is_mmproj = a == "clip" || a.contains("mmproj");
    }
    let fname = path
        .file_name()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if fname.starts_with("mmproj") {
        m.is_mmproj = true;
    }
    Ok(m)
}

// ---------------- varredura ----------------

pub fn default_gguf_dirs(cfg: &Config) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = cfg.models.gguf_dirs.iter().map(PathBuf::from).collect();
    if let Some(h) = dirs::home_dir() {
        for p in [
            h.join(".lmstudio").join("models"),
            h.join(".cache").join("lm-studio").join("models"),
        ] {
            if p.exists() {
                v.push(p);
            }
        }
    }
    v.push(iam_home().join("models"));
    v
}

pub fn default_ollama_dirs(cfg: &Config) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = cfg.models.ollama_dirs.iter().map(PathBuf::from).collect();
    if let Ok(p) = std::env::var("OLLAMA_MODELS") {
        v.push(PathBuf::from(p));
    }
    if let Some(h) = dirs::home_dir() {
        v.push(h.join(".ollama").join("models"));
    }
    v.retain(|p| p.join("manifests").exists());
    v.dedup();
    v
}

pub fn scan(cfg: &Config) -> Vec<GgufModel> {
    let mut out = vec![];
    let split_re = regex::Regex::new(r"-0000[2-9]-of-").unwrap();
    for dir in default_gguf_dirs(cfg) {
        if !dir.exists() {
            continue;
        }
        let mut files: Vec<PathBuf> = ignore::WalkBuilder::new(&dir)
            .hidden(false)
            .git_ignore(false)
            .max_depth(Some(5))
            .build()
            .flatten()
            .map(|e| e.into_path())
            .filter(|p| {
                p.extension()
                    .map(|e| e.eq_ignore_ascii_case("gguf"))
                    .unwrap_or(false)
            })
            .collect();
        files.sort();
        for p in &files {
            let Ok(meta) = read_meta_cached(p) else {
                continue;
            };
            if meta.is_mmproj {
                continue;
            }
            // pula partes 2..N de modelos divididos (-00002-of-00003)
            let fname = p.file_name().unwrap().to_string_lossy().to_string();
            if split_re.is_match(&fname) {
                continue;
            }
            let mmproj = p.parent().and_then(|d| {
                files
                    .iter()
                    .find(|f| {
                        f.parent() == Some(d)
                            && f.file_name()
                                .unwrap()
                                .to_string_lossy()
                                .to_lowercase()
                                .starts_with("mmproj")
                    })
                    .cloned()
            });
            let rel = p.strip_prefix(&dir).unwrap_or(p).with_extension("");
            let id = format!("gguf:{}", rel.to_string_lossy().replace('\\', "/"));
            out.push(GgufModel {
                id,
                size: std::fs::metadata(p).map(|m| m.len()).unwrap_or(0),
                path: p.clone(),
                source: dir.display().to_string(),
                mmproj,
                meta,
            });
        }
    }
    // Ollama: manifests/<registry>/<namespace>/<model>/<tag> → blob GGUF
    for dir in default_ollama_dirs(cfg) {
        let man = dir.join("manifests");
        for e in ignore::WalkBuilder::new(&man)
            .hidden(false)
            .build()
            .flatten()
        {
            if !e.path().is_file() {
                continue;
            }
            let Ok(txt) = std::fs::read_to_string(e.path()) else {
                continue;
            };
            let Ok(v) = serde_json::from_str::<serde_json::Value>(&txt) else {
                continue;
            };
            let layers = v["layers"].as_array().cloned().unwrap_or_default();
            let blob = |mt: &str| {
                layers
                    .iter()
                    .find(|l| l["mediaType"] == mt)
                    .and_then(|l| l["digest"].as_str())
                    .map(|d| dir.join("blobs").join(d.replace(':', "-")))
            };
            let Some(model_blob) = blob("application/vnd.ollama.image.model") else {
                continue;
            };
            if !model_blob.exists() {
                continue;
            }
            let rel = e.path().strip_prefix(&man).unwrap_or(e.path());
            let parts: Vec<String> = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy().to_string())
                .collect();
            if parts.len() < 3 {
                continue;
            }
            let tag = &parts[parts.len() - 1];
            let model = &parts[parts.len() - 2];
            let ns = &parts[parts.len() - 3];
            let name = if ns == "library" {
                format!("{model}:{tag}")
            } else {
                format!("{ns}/{model}:{tag}")
            };
            let meta = read_meta_cached(&model_blob).unwrap_or_default();
            out.push(GgufModel {
                id: format!("gguf:ollama/{name}"),
                size: std::fs::metadata(&model_blob).map(|m| m.len()).unwrap_or(0),
                path: model_blob,
                source: dir.display().to_string(),
                mmproj: blob("application/vnd.ollama.image.projector"),
                meta,
            });
        }
    }
    out
}

pub fn find(cfg: &Config, spec: &str) -> Result<GgufModel> {
    let spec = spec.strip_prefix("gguf:").unwrap_or(spec);
    let p = Path::new(spec);
    if p.is_file() {
        let meta = read_meta(p)?;
        return Ok(GgufModel {
            id: format!("gguf:{}", p.file_stem().unwrap().to_string_lossy()),
            size: std::fs::metadata(p)?.len(),
            path: p.to_path_buf(),
            source: "arquivo".into(),
            mmproj: None,
            meta,
        });
    }
    let all = scan(cfg);
    let low = spec.to_lowercase();
    if let Some(m) = all
        .iter()
        .find(|m| m.id.to_lowercase() == format!("gguf:{low}"))
    {
        return Ok(m.clone());
    }
    // nome exato do arquivo (sem .gguf) tem prioridade
    let by_stem: Vec<&GgufModel> = all
        .iter()
        .filter(|m| {
            m.path
                .file_stem()
                .map(|s| s.to_string_lossy().to_lowercase() == low)
                .unwrap_or(false)
                || m.id.to_lowercase().ends_with(&format!("/{low}"))
        })
        .collect();
    if by_stem.len() == 1 {
        return Ok(by_stem[0].clone());
    }
    let matches: Vec<&GgufModel> = all
        .iter()
        .filter(|m| m.id.to_lowercase().contains(&low))
        .collect();
    match matches.len() {
        0 => bail!("nenhum GGUF corresponde a '{spec}'. Rode `iam models scan`."),
        1 => Ok(matches[0].clone()),
        _ => bail!(
            "'{spec}' é ambíguo; opções:\n{}",
            matches
                .iter()
                .map(|m| format!("  {}", m.id))
                .collect::<Vec<_>>()
                .join("\n")
        ),
    }
}

// ---------------- llama-server ----------------

pub fn find_llama_server(cfg: &Config) -> Option<PathBuf> {
    if let Some(p) = &cfg.models.llama_server {
        let p = PathBuf::from(p);
        if p.exists() {
            return Some(p);
        }
    }
    if let Ok(p) = which::which("llama-server") {
        return Some(p);
    }
    let exe = if cfg!(windows) {
        "llama-server.exe"
    } else {
        "llama-server"
    };
    let local = iam_home().join("bin").join(exe);
    if local.exists() {
        return Some(local);
    }
    // binário que acompanha o LM Studio não é exposto; Ollama e LM Studio continuam servindo via API.
    None
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug)]
pub struct ServerState {
    pub model_id: String,
    pub pid: u32,
    pub port: u16,
    pub ctx: usize,
    pub draft: Option<String>,
    pub started: String,
    #[serde(default)]
    pub last_used: i64,
    #[serde(default)]
    pub est_mb: u64,
}

fn run_dir() -> PathBuf {
    iam_home().join("run").join("llama")
}

fn state_file(model_id: &str) -> PathBuf {
    run_dir().join(format!("{}.json", crate::mcp::sanitize(model_id)))
}

fn save_state(st: &ServerState) {
    let _ = std::fs::create_dir_all(run_dir());
    let _ = std::fs::write(
        state_file(&st.model_id),
        serde_json::to_string_pretty(st).unwrap_or_default(),
    );
}

/// Todos os llama-server iniciados pelo IAM (vivos ou não).
pub fn read_states() -> Vec<ServerState> {
    let mut v: Vec<ServerState> = std::fs::read_dir(run_dir())
        .map(|rd| {
            rd.flatten()
                .filter_map(|e| std::fs::read_to_string(e.path()).ok())
                .filter_map(|s| serde_json::from_str(&s).ok())
                .collect()
        })
        .unwrap_or_default();
    v.sort_by_key(|s| s.last_used);
    v
}

async fn healthy(port: u16) -> bool {
    reqwest::Client::new()
        .get(format!("http://127.0.0.1:{port}/health"))
        .timeout(Duration::from_secs(2))
        .send()
        .await
        .map(|r| r.status().is_success())
        .unwrap_or(false)
}

fn pid_alive(pid: u32) -> bool {
    use sysinfo::{Pid, ProcessesToUpdate, System};
    let mut s = System::new();
    let p = Pid::from_u32(pid);
    s.refresh_processes(ProcessesToUpdate::Some(&[p]), true);
    s.process(p).is_some()
}

/// Servidores prontos para uso. Estados de processos mortos são limpos; os que ainda estão carregando são mantidos.
pub async fn live_states() -> Vec<ServerState> {
    let mut out = vec![];
    for st in read_states() {
        if healthy(st.port).await {
            out.push(st);
        } else if !pid_alive(st.pid) {
            let _ = std::fs::remove_file(state_file(&st.model_id));
        }
    }
    out
}

pub fn kill_pid(pid: u32) {
    if cfg!(windows) {
        let _ = std::process::Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/F", "/T"])
            .output();
    } else {
        let _ = std::process::Command::new("kill")
            .arg(pid.to_string())
            .output();
    }
}

pub fn stop_one(st: &ServerState) {
    kill_pid(st.pid);
    let _ = std::fs::remove_file(state_file(&st.model_id));
    crate::logging::log(
        "unload",
        serde_json::json!({"backend": "llama-server", "model": st.model_id, "port": st.port}),
    );
}

/// Descarrega um modelo (por id/trecho do nome) ou todos (None).
pub fn stop_server(which: Option<&str>) -> Vec<ServerState> {
    let mut stopped = vec![];
    for st in read_states() {
        let hit = match which {
            None => true,
            Some(w) => {
                let w = w.trim_start_matches("gguf:").to_lowercase();
                w.is_empty() || st.model_id.to_lowercase().contains(&w)
            }
        };
        if hit {
            stop_one(&st);
            stopped.push(st);
        }
    }
    stopped
}

/// Callback de progresso: (0.0..=1.0, etapa)
pub type ProgressFn = Arc<dyn Fn(f64, String) + Send + Sync>;

#[derive(Clone, Serialize, Debug)]
pub struct LoadingInfo {
    pub model: String,
    pub pct: f64,
    pub phase: String,
    pub seconds: u64,
    pub error: Option<String>,
}

static LOADING: std::sync::Mutex<Vec<(LoadingInfo, std::time::Instant)>> =
    std::sync::Mutex::new(Vec::new());

/// Modelos sendo carregados agora (e erros recentes), para a interface mostrar o progresso.
pub fn loading_status() -> Vec<LoadingInfo> {
    let mut g = LOADING.lock().unwrap();
    g.retain(|(i, t)| i.error.is_none() || t.elapsed().as_secs() < 120);
    g.iter()
        .map(|(i, t)| {
            let mut i = i.clone();
            if i.error.is_none() {
                i.seconds = t.elapsed().as_secs();
            }
            i
        })
        .collect()
}

pub fn set_loading(model: &str, pct: f64, phase: &str, error: Option<String>) {
    let mut g = LOADING.lock().unwrap();
    match g.iter_mut().find(|(i, _)| i.model == model) {
        Some((i, _)) => {
            i.pct = pct;
            i.phase = phase.into();
            i.error = error;
        }
        None => g.push((
            LoadingInfo {
                model: model.into(),
                pct,
                phase: phase.into(),
                seconds: 0,
                error,
            },
            std::time::Instant::now(),
        )),
    }
}

static CANCEL: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// Pede para cancelar o carregamento de um modelo (o laço de carregamento verifica a cada 0,5 s).
pub fn request_cancel(model: &str) {
    let m = model.trim_start_matches("gguf:").to_string();
    let mut g = CANCEL.lock().unwrap();
    if !g.contains(&m) {
        g.push(m);
    }
}

fn is_cancelled(model: &str) -> bool {
    let m = model.trim_start_matches("gguf:");
    CANCEL.lock().unwrap().iter().any(|c| c == m)
}

fn take_cancel(model: &str) {
    let m = model.trim_start_matches("gguf:");
    CANCEL.lock().unwrap().retain(|c| c != m);
}

pub fn clear_loading(model: &str) {
    LOADING.lock().unwrap().retain(|(i, _)| i.model != model);
}

/// Etapa legível a partir das últimas linhas do log do llama-server.
fn phase_from_log(log: &str) -> &'static str {
    let tail: String = log
        .chars()
        .rev()
        .take(4000)
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    let t = tail.to_lowercase();
    if t.contains("listening") || t.contains("model loaded") || t.contains("all slots are idle") {
        "pronto"
    } else if t.contains("warming up") || t.contains("warmup") {
        "aquecendo"
    } else if t.contains("llama_context")
        || t.contains("kv_cache")
        || t.contains("kv cache")
        || t.contains("graph")
    {
        "criando contexto (KV cache)"
    } else if t.contains("load_tensors") || t.contains("offload") || t.contains("buffer size") {
        "carregando pesos"
    } else if t.contains("mmproj") || t.contains("clip") {
        "carregando visão (mmproj)"
    } else if t.contains("llama_model_loader") || t.contains("gguf") {
        "lendo metadados"
    } else {
        "iniciando"
    }
}

/// Contexto real por slot informado pelo llama-server depois de carregar.
fn real_ctx_from_log(log: &str) -> Option<usize> {
    let re = regex::Regex::new(r"n_ctx_slot\s*=\s*(\d+)").ok()?;
    if let Some(c) = re.captures_iter(log).last() {
        return c[1].parse().ok();
    }
    let re = regex::Regex::new(r"llama_context:\s*n_ctx\s*=\s*(\d+)").ok()?;
    re.captures_iter(log).last().and_then(|c| c[1].parse().ok())
}

/// Memória (MB) usada por um processo.
fn process_mb(pid: u32) -> u64 {
    use sysinfo::{Pid, ProcessesToUpdate, System};
    let mut s = System::new();
    let p = Pid::from_u32(pid);
    s.refresh_processes(ProcessesToUpdate::Some(&[p]), true);
    s.process(p).map(|p| p.memory() / 1_048_576).unwrap_or(0)
}

async fn vram_used_mb() -> u64 {
    let Ok(o) = tokio::process::Command::new("nvidia-smi")
        .args(["--query-gpu=memory.used", "--format=csv,noheader,nounits"])
        .output()
        .await
    else {
        return 0;
    };
    String::from_utf8_lossy(&o.stdout)
        .lines()
        .filter_map(|l| l.trim().parse::<u64>().ok())
        .sum()
}

/// llama-server residente: cada modelo roda no seu processo/porta e continua carregado entre execuções do IAM.
/// Opções aceitas pelo llama-server instalado (os nomes mudam entre versões do llama.cpp).
fn server_help(bin: &Path) -> String {
    static CACHE: std::sync::Mutex<Option<(PathBuf, String)>> = std::sync::Mutex::new(None);
    let mut g = CACHE.lock().unwrap();
    if let Some((p, h)) = g.as_ref() {
        if p == bin {
            return h.clone();
        }
    }
    let mut cmd = std::process::Command::new(bin);
    cmd.arg("--help").stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let h = cmd
        .output()
        .map(|o| {
            format!(
                "{}{}",
                String::from_utf8_lossy(&o.stdout),
                String::from_utf8_lossy(&o.stderr)
            )
        })
        .unwrap_or_default();
    *g = Some((bin.to_path_buf(), h.clone()));
    h
}

/// Separa as opções do preset que o llama-server instalado aceita. Uma opção longa desconhecida
/// é descartada junto com o valor que vem depois dela (se o próximo item não começar com "-").
/// Sem texto de ajuda (binário não respondeu), passa tudo.
/// Escolhe camadas na GPU e experts na RAM para caber em `free_mb` de VRAM.
/// Prefere todas as camadas na GPU com o mínimo de experts na RAM (MoE); se nem assim couber,
/// tira camadas inteiras da GPU. Retorna (gpu_layers, cpu_moe).
pub(crate) fn plan_split(m: &GgufModel, ctx: usize, free_mb: u64) -> (i32, i32) {
    let blocks = m.meta.block_count.unwrap_or(32).max(1) as i32;
    let moe = m.meta.expert_count.unwrap_or(0) > 1;
    if free_mb < 512 {
        return (0, 0);
    }
    let fits = |g: i32, c: i32| crate::sysmon::estimate_split_mb(m, ctx, g, c).0 <= free_mb;
    if moe {
        for c in 0..=blocks {
            if fits(blocks, c) {
                return (blocks, c);
            }
        }
    } else if fits(blocks, 0) {
        return (blocks, 0);
    }
    let c = if moe { blocks } else { 0 };
    for g in (0..blocks).rev() {
        if fits(g, c) {
            return (g, c);
        }
    }
    (0, c)
}

pub(crate) fn filter_server_args(help: &str, args: &[String]) -> (Vec<String>, Vec<String>) {
    let (mut keep, mut skip) = (Vec::new(), Vec::new());
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        let name = a.split('=').next().unwrap_or(a);
        let unknown = !help.trim().is_empty() && name.starts_with("--") && !has_flag(help, name);
        let takes_value = !a.contains('=')
            && args.get(i + 1).map(|n| !n.starts_with('-')).unwrap_or(false);
        let n = if takes_value { 2 } else { 1 };
        let chunk = &args[i..(i + n).min(args.len())];
        if unknown {
            skip.extend_from_slice(chunk);
        } else {
            keep.extend_from_slice(chunk);
        }
        i += n;
    }
    (keep, skip)
}

fn has_flag(help: &str, flag: &str) -> bool {
    help.split(|c: char| c.is_whitespace() || c == ',')
        .any(|w| w == flag)
}

/// Uma trava para o processo inteiro: dois carregamentos ao mesmo tempo disputariam porta, log e memória.
static LOAD_LOCK: Mutex<()> = Mutex::const_new(());

#[derive(Clone, Default)]
pub struct ServerManager;

impl ServerManager {
    /// Garante que o GGUF está carregado (sem descarregar os outros, salvo falta de memória/limite) e devolve (url /v1, id).
    pub async fn ensure(&self, cfg: &Config, spec: &str) -> Result<(String, String)> {
        self.ensure_with(cfg, spec, None).await
    }

    pub async fn ensure_with(
        &self,
        cfg: &Config,
        spec: &str,
        progress: Option<ProgressFn>,
    ) -> Result<(String, String)> {
        let _g = match LOAD_LOCK.try_lock() {
            Ok(g) => g,
            Err(_) => {
                let id = find(cfg, spec).map(|m| m.id).unwrap_or_else(|_| spec.to_string());
                set_loading(&id, 0.0, "na fila (outro modelo está carregando)", None);
                loop {
                    if let Ok(g) = LOAD_LOCK.try_lock() {
                        break g;
                    }
                    if is_cancelled(&id) {
                        take_cancel(&id);
                        clear_loading(&id);
                        bail!("carregamento cancelado");
                    }
                    tokio::time::sleep(Duration::from_millis(300)).await;
                }
            }
        };
        let model = find(cfg, spec)?;
        for mut st in live_states().await {
            if st.model_id == model.id {
                st.last_used = chrono::Utc::now().timestamp();
                save_state(&st);
                return Ok((format!("http://127.0.0.1:{}/v1", st.port), model.id));
            }
        }
        let st = self.load_inner(cfg, &model, progress).await?;
        Ok((format!("http://127.0.0.1:{}/v1", st.port), model.id))
    }

    pub async fn load(
        &self,
        cfg: &Config,
        model: &GgufModel,
        progress: Option<ProgressFn>,
    ) -> Result<ServerState> {
        let _g = match LOAD_LOCK.try_lock() {
            Ok(g) => g,
            Err(_) => {
                set_loading(
                    &model.id,
                    0.0,
                    "na fila (outro modelo está carregando)",
                    None,
                );
                loop {
                    if let Ok(g) = LOAD_LOCK.try_lock() {
                        break g;
                    }
                    if is_cancelled(&model.id) {
                        take_cancel(&model.id);
                        clear_loading(&model.id);
                        bail!("carregamento cancelado");
                    }
                    tokio::time::sleep(Duration::from_millis(300)).await;
                }
            }
        };
        if let Some(st) = live_states()
            .await
            .into_iter()
            .find(|s| s.model_id == model.id)
        {
            stop_one(&st);
        }
        self.load_inner(cfg, model, progress).await
    }

    async fn load_inner(
        &self,
        cfg: &Config,
        model: &GgufModel,
        progress: Option<ProgressFn>,
    ) -> Result<ServerState> {
        take_cancel(&model.id);
        set_loading(&model.id, 0.0, "preparando", None);
        let r = self.load_inner2(cfg, model, progress).await;
        let cancelled = is_cancelled(&model.id);
        take_cancel(&model.id);
        match &r {
            Ok(_) => clear_loading(&model.id),
            Err(_) if cancelled => clear_loading(&model.id),
            Err(e) => set_loading(&model.id, 0.0, "erro", Some(format!("{e:#}"))),
        }
        r
    }

    async fn load_inner2(
        &self,
        cfg: &Config,
        model: &GgufModel,
        progress: Option<ProgressFn>,
    ) -> Result<ServerState> {
        let report = |pct: f64, phase: &str| {
            set_loading(&model.id, pct, phase, None);
            if let Some(p) = &progress {
                p(pct, phase.to_string());
            }
        };
        let bin = find_llama_server(cfg).ok_or_else(|| {
            anyhow!(
                "llama-server não encontrado. Baixe o llama.cpp (https://github.com/ggml-org/llama.cpp/releases), \
                 extraia em ~/.iam/bin ou defina models.llama_server no config.toml. \
                 Alternativa: carregue o modelo no LM Studio/Ollama e use-o pelo provedor deles."
            )
        })?;
        let preset = cfg.preset_for(&model.id);
        let ctx = preset.context_length.unwrap_or(if cfg.models.gguf_ctx > 0 {
            cfg.models.gguf_ctx
        } else {
            cfg.context_window
        });
        let (w, kv) = crate::sysmon::estimate_gguf_mb(model, ctx);
        let need = w + kv;
        // limite de modelos simultâneos e memória: descarrega o usado há mais tempo
        let mut live = live_states().await;
        while live.len() >= cfg.models.max_loaded.max(1) {
            let old = live.remove(0);
            crate::logging::log(
                "evict",
                serde_json::json!({"model": old.model_id, "reason": "limite models.max_loaded"}),
            );
            stop_one(&old);
        }
        let mut oversize_note = String::new();
        loop {
            let sys = crate::sysmon::snapshot().await;
            let avail = sys.ram_available_mb + sys.vram_free_mb();
            if need <= avail || live.is_empty() {
                if need > avail {
                    oversize_note = format!(
                        "não cabe na memória livre (precisa ~{:.0} GB, livres {:.0} GB): o resto é lido do disco e pode levar dezenas de minutos",
                        need as f64 / 1024.0,
                        avail as f64 / 1024.0
                    );
                    crate::logging::log(
                        "load",
                        serde_json::json!({"warning": "memória possivelmente insuficiente", "need_mb": need, "available_mb": avail, "model": model.id}),
                    );
                }
                break;
            }
            let old = live.remove(0);
            crate::logging::log(
                "evict",
                serde_json::json!({"model": old.model_id, "reason": "memória", "need_mb": need, "available_mb": avail}),
            );
            stop_one(&old);
            tokio::time::sleep(Duration::from_millis(800)).await;
        }
        let used: Vec<u16> = live.iter().map(|s| s.port).collect();
        let mut port = cfg.models.gguf_port;
        while used.contains(&port) || std::net::TcpListener::bind(("127.0.0.1", port)).is_err() {
            port += 1;
        }
        let help = server_help(&bin);
        let is_embedding = cfg
            .roles
            .embedding
            .as_deref()
            .map(|e| {
                let e = e.trim_start_matches("gguf:").to_lowercase();
                let id = model.id.trim_start_matches("gguf:").to_lowercase();
                !e.is_empty() && (id.contains(&e) || e.contains(&id))
            })
            .unwrap_or(false);
        let mut cmd = std::process::Command::new(&bin);
        cmd.arg("-m")
            .arg(&model.path)
            .args(["--host", "127.0.0.1", "--port", &port.to_string()])
            .args(["-c", &ctx.to_string()])
            .arg("--jinja")
            .args(["--alias", &model.id]);
        // Camadas na GPU. Negativo = automático: o llama-server mede a VRAM livre e decide quantas
        // camadas (e quantos experts de MoE) cabem. Forçar 999 sem caber faz o Windows usar a
        // "memória compartilhada da GPU" (RAM via PCIe), e o carregamento passa de 30 minutos.
        let mut ngl = preset.gpu_layers.unwrap_or(cfg.models.gpu_layers);
        let mut cpu_moe = preset.cpu_moe;
        let user_args = preset.server_args.clone();
        let has_arg = |names: &[&str]| {
            user_args
                .iter()
                .any(|a| names.contains(&a.split('=').next().unwrap_or(a)))
        };
        // -ngl / --n-cpu-moe passados à mão em server_args: o usuário decide, o IAM não mexe
        let manual_split = has_arg(&["-ngl", "--n-gpu-layers", "--gpu-layers", "--n-cpu-moe", "-ncmoe", "--cpu-moe", "-cmoe"]);
        // -ot/--override-tensor faz o --fit do llama-server abortar ("tensor_buft_overrides already
        // set by user") e ele cai no padrão (tudo na GPU), estourando a VRAM. Nesse caso o IAM
        // calcula a divisão ele mesmo a partir da VRAM livre.
        let has_override = has_arg(&["-ot", "--override-tensor", "--override-tensors"]);
        let mut split_note = String::new();
        if ngl < 0 && cpu_moe.is_none() && has_override && !manual_split {
            let sys = crate::sysmon::snapshot().await;
            let margin = preset.vram_margin_mb.unwrap_or(1536) as u64;
            let free = sys.vram_free_mb().saturating_sub(margin);
            let (g, c) = plan_split(model, ctx, free);
            ngl = g;
            cpu_moe = Some(c);
            let (gpu_mb, ram_mb) = crate::sysmon::estimate_split_mb(model, ctx, g, c);
            split_note = format!(
                "divisão calculada pelo IAM: {} camadas na GPU{} · ~{:.1} GB GPU / ~{:.1} GB RAM",
                g,
                if c > 0 { format!(", experts de {c} camadas na RAM") } else { String::new() },
                gpu_mb as f64 / 1024.0,
                ram_mb as f64 / 1024.0
            );
            crate::logging::log(
                "load",
                serde_json::json!({"model": model.id, "info": split_note, "vram_free_mb": sys.vram_free_mb(), "gpu_layers": g, "cpu_moe": c}),
            );
        }
        let auto_fit = ngl < 0 && cpu_moe.is_none() && !has_override && !manual_split && has_flag(&help, "--fit");
        if manual_split {
            if has_flag(&help, "--fit") {
                cmd.args(["--fit", "off"]);
            }
        } else if auto_fit {
            cmd.args(["--fit", "on"]);
            if let Some(m) = preset.vram_margin_mb.filter(|_| has_flag(&help, "--fit-target")) {
                cmd.args(["--fit-target", &m.to_string()]);
            }
        } else {
            // divisão escolhida pelo usuário: o llama-server não mexe nela
            if has_flag(&help, "--fit") {
                cmd.args(["--fit", "off"]);
            }
            cmd.args(["-ngl", &(if ngl < 0 { 999 } else { ngl }).to_string()]);
            match cpu_moe {
                Some(n) if n < 0 && has_flag(&help, "--cpu-moe") => {
                    cmd.arg("--cpu-moe");
                }
                Some(n) if n > 0 && has_flag(&help, "--n-cpu-moe") => {
                    cmd.args(["--n-cpu-moe", &n.to_string()]);
                }
                _ => {}
            }
        }
        // um slot só: o IAM manda um pedido por vez por modelo; menos slots = menos memória de computação
        let par = preset.parallel.unwrap_or(cfg.models.parallel);
        if par > 0 && has_flag(&help, "--parallel") {
            cmd.args(["--parallel", &par.to_string()]);
        }
        // opções de carregamento estilo LM Studio (só as que o llama-server instalado conhece)
        let mut opt = |flag: &str, val: Option<String>| {
            if let Some(v) = val {
                if has_flag(&help, flag) {
                    cmd.args([flag, &v]);
                }
            }
        };
        opt("--batch-size", preset.batch_size.map(|x| x.to_string()));
        opt("--ubatch-size", preset.ubatch_size.map(|x| x.to_string()));
        opt("--ctx-checkpoints", preset.ctx_checkpoints.map(|x| x.to_string()));
        opt("--rope-freq-base", preset.rope_freq_base.map(|x| x.to_string()));
        opt("--rope-freq-scale", preset.rope_freq_scale.map(|x| x.to_string()));
        opt("--lazy-mode", preset.lazy_mode.clone().filter(|m| !m.is_empty()));
        opt("--cache-type-k", preset.cache_type_k.clone().filter(|m| !m.is_empty()));
        opt("--cache-type-v", preset.cache_type_v.clone().filter(|m| !m.is_empty()));
        opt("--chat-template-file", preset.chat_template_file.clone().filter(|m| !m.is_empty()));
        opt("--reasoning-budget", preset.reasoning_budget.map(|x| x.to_string()).or_else(|| {
            (preset.reasoning.as_deref() == Some("off")).then(|| "0".to_string())
        }));
        if let (Some(n), Some(arch)) = (preset.experts_used, model.meta.architecture.as_ref()) {
            opt("--override-kv", Some(format!("{arch}.expert_used_count=int:{n}")));
        }
        match preset.kv_unified {
            Some(true) if has_flag(&help, "--kv-unified") => {
                cmd.arg("--kv-unified");
            }
            Some(false) if has_flag(&help, "--no-kv-unified") => {
                cmd.arg("--no-kv-unified");
            }
            _ => {}
        }
        if preset.kv_offload == Some(false) && has_flag(&help, "--no-kv-offload") {
            cmd.arg("--no-kv-offload");
        }
        if preset.context_shift == Some(true) && has_flag(&help, "--context-shift") {
            cmd.arg("--context-shift");
        }
        if let Some(mm) = &model.mmproj {
            // com um modelo de visão definido em roles.vision, o principal não precisa do próprio mmproj
            let vision_role = cfg
                .roles
                .vision
                .as_deref()
                .map(|v| {
                    let v = v.trim_start_matches("gguf:").to_lowercase();
                    model.id.to_lowercase().contains(&v) || v.contains(&model.id.trim_start_matches("gguf:").to_lowercase())
                });
            let skip = if !cfg.roles.vision_enabled {
                true
            } else {
                match preset.vision {
                    Some(v) => !v,
                    None => cfg.models.skip_mmproj_with_vision_role && vision_role == Some(false),
                }
            };
            if skip {
                crate::logging::log(
                    "load",
                    serde_json::json!({"model": model.id, "info": "mmproj não carregado (visão desligada para este modelo ou feita por roles.vision)"}),
                );
            } else {
                cmd.arg("--mmproj").arg(mm);
            }
        }
        let load_mode = if preset.mlock == Some(true) {
            Some("mlock".to_string())
        } else if preset.mmap == Some(false) {
            Some("none".to_string())
        } else if preset.mmap == Some(true) {
            Some("mmap".to_string())
        } else {
            cfg.models.load_mode.clone()
        };
        if let Some(mode) = &load_mode {
            // "none" = sem mmap (leitura sequencial; melhor para discos lentos/rede)
            if has_flag(&help, "--load-mode") {
                cmd.args(["--load-mode", mode]);
            } else if mode == "none" && has_flag(&help, "--no-mmap") {
                cmd.arg("--no-mmap");
            } else if mode == "mlock" && has_flag(&help, "--mlock") {
                cmd.arg("--mlock");
            }
        }
        if let Some(fa) = preset.flash_attention {
            cmd.args(["--flash-attn", if fa { "on" } else { "off" }]);
        }
        if let Some(t) = preset.threads {
            cmd.args(["-t", &t.to_string()]);
        }
        let mut draft_id = None;
        if let Some(d) = &preset.draft_model {
            let dm = find(cfg, d)?;
            cmd.arg("--model-draft").arg(&dm.path).args([
                "-ngld",
                &(if ngl < 0 { 999 } else { ngl }).to_string(),
            ]);
            let n = preset.draft_max.unwrap_or(16).to_string();
            if has_flag(&help, "--spec-draft-n-max") {
                cmd.args(["--spec-draft-n-max", &n]);
            } else if has_flag(&help, "--draft-max") {
                cmd.args(["--draft-max", &n]);
            }
            draft_id = Some(dm.id);
        }
        cmd.args(&cfg.models.extra_args);
        if is_embedding && has_flag(&help, "--embeddings") {
            cmd.arg("--embeddings");
            // vários textos por lote
            if has_flag(&help, "--ubatch-size") {
                cmd.args(["--ubatch-size", "2048", "--batch-size", "2048"]);
            }
        }
        let (args, skipped) = filter_server_args(&help, &preset.server_args);
        if !skipped.is_empty() {
            crate::logging::log(
                "load",
                serde_json::json!({"warning": "opções ignoradas (llama-server desatualizado?)", "args": skipped, "model": model.id}),
            );
        }
        cmd.args(&args);
        let logdir = iam_home().join("logs");
        std::fs::create_dir_all(&logdir)?;
        let logfile = logdir.join(format!("llama-server-{port}.log"));
        let log = std::fs::File::create(&logfile)?;
        cmd.stdout(Stdio::from(log.try_clone()?))
            .stderr(Stdio::from(log))
            .stdin(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000 | 0x00000200); // sem janela, novo grupo de processos
        }
        let t0 = std::time::Instant::now();
        let mut child = cmd
            .spawn()
            .with_context(|| format!("falha ao iniciar {}", bin.display()))?;
        let st = ServerState {
            model_id: model.id.clone(),
            pid: child.id(),
            port,
            ctx,
            draft: draft_id,
            started: chrono::Local::now().to_rfc3339(),
            last_used: chrono::Utc::now().timestamp(),
            est_mb: need,
        };
        save_state(&st);
        report(0.01, "iniciando llama-server");
        let vram0 = vram_used_mb().await;
        let weights_mb = (w as f64).max(1.0);
        let mut best = 0.0f64;
        let mut vram = 0.0f64;
        // sem tempo máximo fixo: desiste só se nada mudar (memória, log) por 15 minutos
        let mut last_change = std::time::Instant::now();
        let mut last_sig = (0u64, 0usize);
        for tick in 0u64.. {
            if is_cancelled(&model.id) {
                let _ = child.kill();
                kill_pid(st.pid);
                let _ = child.wait();
                let _ = std::fs::remove_file(state_file(&st.model_id));
                crate::logging::log(
                    "load",
                    serde_json::json!({"backend": "llama-server", "model": model.id, "cancelled": true, "seconds": t0.elapsed().as_secs_f64()}),
                );
                bail!("carregamento cancelado");
            }
            if let Ok(Some(code)) = child.try_wait() {
                let _ = std::fs::remove_file(state_file(&st.model_id));
                let tail = std::fs::read_to_string(&logfile).unwrap_or_default();
                let tail: String = tail
                    .lines()
                    .rev()
                    .take(8)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect::<Vec<_>>()
                    .join("\n");
                let low = tail.to_lowercase();
                let hint = if low.contains("unknown pre-tokenizer")
                    || low.contains("unknown model architecture")
                    || low.contains("unknown architecture")
                {
                    "\n\nDica: este modelo é mais novo que o seu llama.cpp. Atualize com scripts\\baixar-llama.ps1 (Windows) ou scripts/instalar.sh (Linux), ou carregue-o pelo LM Studio."
                } else if low.contains("out of memory")
                    || low.contains("failed to allocate")
                    || low.contains("cudamalloc")
                {
                    "\n\nDica: faltou memória. Reduza o contexto (iam models preset \"<modelo>\" context_length=8192), use uma quantização menor ou descarregue outros modelos."
                } else {
                    ""
                };
                bail!(
                    "llama-server encerrou ({code}). Últimas linhas de {}:\n{tail}{hint}",
                    logfile.display()
                );
            }
            if healthy(port).await {
                // o llama-server pode ter reduzido o contexto para caber (--fit): usa o valor real
                let logtxt = std::fs::read_to_string(&logfile).unwrap_or_default();
                let mut st = st;
                let mut ready_msg = "pronto".to_string();
                if let Some(real) = real_ctx_from_log(&logtxt) {
                    if real > 0 && real < ctx {
                        let slots = regex::Regex::new(r"n_slots\s*=\s*(\d+)")
                            .ok()
                            .and_then(|re| re.captures_iter(&logtxt).last().and_then(|c| c[1].parse::<usize>().ok()))
                            .unwrap_or(1)
                            .max(1);
                        let unified = logtxt.contains("kv_unified = 'true'");
                        let total = if unified { real } else { real * slots };
                        st.ctx = real;
                        save_state(&st);
                        ready_msg = if total + 256 < ctx {
                            format!("pronto · contexto reduzido de {ctx} para {real} tokens para caber na memória")
                        } else {
                            format!("pronto · {real} tokens por conversa ({slots} simultâneas)")
                        };
                        crate::logging::log(
                            "load",
                            serde_json::json!({"model": model.id, "warning": "contexto reduzido pelo llama-server", "requested": ctx, "real": real}),
                        );
                    }
                }
                report(1.0, &ready_msg);
                crate::logging::log(
                    "load",
                    serde_json::json!({"backend": "llama-server", "model": model.id, "ctx": ctx, "port": port, "seconds": t0.elapsed().as_secs_f64(), "draft": st.draft, "est_mb": need}),
                );
                std::mem::forget(child); // continua residente depois que o IAM sair
                return Ok(st);
            }
            // progresso estimado: memória do processo (RAM) + VRAM nova, em relação ao tamanho dos pesos
            let rss = process_mb(st.pid) as f64;
            if tick % 4 == 0 {
                vram = vram_used_mb().await.saturating_sub(vram0) as f64;
            }
            let logtxt = std::fs::read_to_string(&logfile).unwrap_or_default();
            let phase = phase_from_log(&logtxt);
            let mut pct = ((rss + vram) / weights_mb).min(1.0) * 0.92;
            if phase.starts_with("criando") {
                pct = pct.max(0.93);
            } else if phase == "aquecendo" || phase == "pronto" {
                pct = pct.max(0.97);
            }
            best = best.max(pct.min(0.99));
            let el = t0.elapsed().as_secs();
            let mut text = format!(
                "{phase} · {:.1} de {:.1} GB na memória · {}:{:02}",
                (rss + vram) / 1024.0,
                weights_mb / 1024.0,
                el / 60,
                el % 60
            );
            if !split_note.is_empty() && el < 20 {
                text.push_str(" · ");
                text.push_str(&split_note);
            }
            if !oversize_note.is_empty() {
                text.push_str(" · ");
                text.push_str(&oversize_note);
            }
            report(best, &text);
            let sig = ((rss + vram) as u64 / 64, logtxt.len());
            if sig != last_sig {
                last_sig = sig;
                last_change = std::time::Instant::now();
            } else if last_change.elapsed() > Duration::from_secs(15 * 60) {
                let _ = child.kill();
                kill_pid(st.pid);
                let _ = std::fs::remove_file(state_file(&st.model_id));
                bail!(
                    "o llama-server ficou 15 minutos sem progresso carregando {}. {}Tente um contexto menor, uma quantização menor ou feche outros programas.",
                    model.id,
                    if oversize_note.is_empty() { String::new() } else { format!("Ele {oversize_note}. ") }
                );
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        unreachable!()
    }
}

pub fn human_size(b: u64) -> String {
    format!("{:.1} GB", b as f64 / 1e9)
}

#[cfg(test)]
mod ctx_log {
    #[test]
    fn le_contexto_real() {
        let log = "I srv    load_model: initializing, n_slots = 1, n_ctx_slot = 14080, kv_unified = 'false'";
        assert_eq!(super::real_ctx_from_log(log), Some(14080));
        assert_eq!(super::real_ctx_from_log("nada"), None);
    }
}

#[cfg(test)]
mod split_tests {
    use super::*;
    #[test]
    fn plan_split_cloudroom_12gb() {
        let mut meta = GgufMeta::default();
        meta.block_count = Some(40);
        meta.expert_count = Some(256);
        meta.ple_bytes = 11_521_000_000;
        let m = GgufModel {
            id: "gguf:x/cloudroom".into(),
            path: "x.gguf".into(),
            size: 24_108_527_168,
            source: "t".into(),
            mmproj: None,
            meta,
        };
        let free = 12288 - 900 - 1536;
        let (g, c) = plan_split(&m, 12000, free);
        let (gpu, _) = crate::sysmon::estimate_split_mb(&m, 12000, g, c);
        println!("ngl={g} cpu_moe={c} gpu={gpu}MB free={free}");
        assert_eq!(g, 40);
        assert!(c > 0 && c < 40);
        assert!(gpu <= free);
        assert_eq!(plan_split(&m, 12000, 100), (0, 0));
    }
}
