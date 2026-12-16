//! Configuração global (~/.iam/config.toml) + configuração de projeto (./.iam/config.toml).

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderCfg {
    /// URL base compatível com OpenAI (termina em /v1)
    pub base_url: String,
    #[serde(default)]
    pub api_key: Option<String>,
    /// lmstudio | ollama | openai (genérico: llama.cpp, vLLM, LocalAI, Jan...)
    #[serde(default = "default_kind")]
    pub kind: String,
    #[serde(default = "yes")]
    pub enabled: bool,
}

fn default_kind() -> String {
    "openai".into()
}
fn yes() -> bool {
    true
}

/// Integração opcional com o Gauss8D (`invram-run`): Qwen4-35B-A3B em 12 GB de VRAM,
/// exposto como um servidor OpenAI-compatível (normalmente em http://127.0.0.1:8088/v1).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Gauss8dCfg {
    /// Liga/desliga o provider Gauss8D no IAM. O `invram-run` roda como servidor externo.
    #[serde(default)]
    pub enabled: bool,
    /// URL base OpenAI-compatível do invram-run.
    #[serde(default = "gauss8d_url")]
    pub base_url: String,
    /// Chave local aceita pelo invram-run (qualquer valor não vazio costuma servir).
    #[serde(default = "gauss8d_key")]
    pub api_key: String,
    /// ID do modelo servido (o padrão do invram-run é `invram-g8d-local`).
    #[serde(default = "gauss8d_model")]
    pub model: String,
    /// Janela de contexto usada pelo IAM para esse modelo.
    /// O runner precisa ser iniciado com `--max-seq-len` igual ou maior.
    #[serde(default = "gauss8d_ctx")]
    pub context_length: usize,
    /// Penalidade de presença padrão para requisições do Gauss8D (1.0 reduz loops).
    /// Um preset de modelo com `presence_penalty` explícito tem prioridade.
    #[serde(default = "gauss8d_presence")]
    pub presence_penalty: f32,
    /// Edição do engram a iniciar: `none` (Zero-Engram) ou `full` (Full-Engram).
    #[serde(default = "gauss8d_engram")]
    pub engram: String,
    /// Inicia o runner automaticamente quando o servidor web do IAM sobe.
    #[serde(default)]
    pub auto_start: bool,
    /// Comando de shell para iniciar o runner. Placeholders: {max_seq_len}, {engram}.
    #[serde(default)]
    pub start_command: String,
    /// Comando de shell para parar o runner.
    #[serde(default)]
    pub stop_command: String,
}

impl Default for Gauss8dCfg {
    fn default() -> Self {
        Self {
            enabled: false,
            base_url: gauss8d_url(),
            api_key: gauss8d_key(),
            model: gauss8d_model(),
            context_length: gauss8d_ctx(),
            presence_penalty: gauss8d_presence(),
            engram: gauss8d_engram(),
            auto_start: false,
            start_command: String::new(),
            stop_command: String::new(),
        }
    }
}

impl Gauss8dCfg {
    /// Normaliza valores vindos do arquivo de configuração ou da interface web.
    pub fn normalize(&mut self) {
        self.base_url = self.base_url.trim().trim_end_matches('/').to_string();
        if self.base_url.is_empty() {
            self.base_url = gauss8d_url();
        }
        // Aceita "http://host:8088" e completa o /v1 da API OpenAI-compatível.
        if let Some(rest) = self
            .base_url
            .strip_prefix("http://")
            .or_else(|| self.base_url.strip_prefix("https://"))
        {
            if !rest.contains('/') {
                self.base_url.push_str("/v1");
            }
        }
        self.api_key = self.api_key.trim().to_string();
        self.model = self.model.trim().to_string();
        self.context_length = self.context_length.clamp(1024, 1_000_000);
        self.presence_penalty = self.presence_penalty.clamp(-2.0, 2.0);
        self.engram = self.engram.trim().to_lowercase();
        if self.engram != "full" {
            self.engram = "none".into();
        }
        self.start_command = self.start_command.trim().to_string();
        self.stop_command = self.stop_command.trim().to_string();
    }
}

fn gauss8d_url() -> String {
    "http://127.0.0.1:8088/v1".into()
}
fn gauss8d_key() -> String {
    "invram-local".into()
}
fn gauss8d_model() -> String {
    "invram-g8d-local".into()
}
fn gauss8d_ctx() -> usize {
    131_072
}
fn gauss8d_presence() -> f32 {
    1.0
}
fn gauss8d_engram() -> String {
    "none".into()
}

/// Modo Uncensored: atalho de pré-prompt + par de modelos para alternar entre
/// o chat uncensored (ex.: Qwen4 Cloudroom GGUF) e o contexto longo (Gauss8D).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UncensoredCfg {
    /// Mostra o seletor "Normal / Uncensored / Uncensored 1M" na barra do chat.
    #[serde(default)]
    pub enabled: bool,
    /// Pré-prompt aplicado ao entrar no modo (arquivo em ~/.iam/prompts).
    #[serde(default = "unc_prompt")]
    pub prompt: String,
    /// Modelo do atalho "Uncensored" (chat normal, normalmente o GGUF uncensored).
    #[serde(default)]
    pub chat_model: String,
    /// Modelo do atalho "Uncensored 1M" (tarefas de agente/contexto longo).
    #[serde(default)]
    pub agent_model: String,
    /// Ao trocar pelo modo, libera VRAM: descarrega o modelo de chat ao entrar no
    /// Gauss8D e coloca o Gauss8D em park ao voltar ao chat (útil em 12 GB).
    #[serde(default)]
    pub free_vram_on_switch: bool,
}

impl Default for UncensoredCfg {
    fn default() -> Self {
        Self {
            enabled: false,
            prompt: unc_prompt(),
            chat_model: String::new(),
            agent_model: String::new(),
            free_vram_on_switch: false,
        }
    }
}

impl UncensoredCfg {
    pub fn normalize(&mut self) {
        self.prompt = self.prompt.trim().to_string();
        if self.prompt.is_empty() {
            self.prompt = unc_prompt();
        }
        self.chat_model = self.chat_model.trim().to_string();
        self.agent_model = self.agent_model.trim().to_string();
    }
}

fn unc_prompt() -> String {
    "uncensored".into()
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct WebCfg {
    /// duckduckgo | searxng | brave
    #[serde(default = "ddg")]
    pub search_engine: String,
    #[serde(default)]
    pub searxng_url: Option<String>,
    #[serde(default)]
    pub brave_api_key: Option<String>,
}
fn ddg() -> String {
    "duckduckgo".into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrowserCfg {
    /// Caminho do Chrome/Edge/Chromium. Vazio = detecção automática.
    #[serde(default)]
    pub chrome_path: Option<String>,
    #[serde(default = "port")]
    pub debug_port: u16,
    /// Perfil dedicado do navegador controlado pelo agente (mantém logins entre sessões).
    #[serde(default)]
    pub user_data_dir: Option<String>,
    /// Abre o navegador sem janela (automático em Linux sem tela)
    #[serde(default)]
    pub headless: bool,
    /// Navegador padrão da ferramenta browser: "proprio" (perfil do IAM), "usuario" (Chrome/Edge aberto
    /// do usuário, via chrome://inspect/#remote-debugging, sem extensão) ou "auto" (usuário, se disponível)
    #[serde(default = "proprio")]
    pub mode: String,
}
fn nb_tokens() -> usize {
    6000
}
fn proprio() -> String {
    "proprio".into()
}
fn port() -> u16 {
    9222
}
impl Default for BrowserCfg {
    fn default() -> Self {
        Self {
            chrome_path: None,
            debug_port: 9222,
            user_data_dir: None,
            headless: false,
            mode: proprio(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct GithubCfg {
    #[serde(default)]
    pub token: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LinkPeer {
    pub name: String,
    /// ex.: http://desktop.tailnet:7420 (Tailscale/Headscale) ou http://192.168.0.10:7420
    pub url: String,
    #[serde(default)]
    pub token: Option<String>,
    #[serde(default = "yes")]
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LinkCfg {
    #[serde(default = "listen")]
    pub listen: String,
    /// Token exigido pelos peers que se conectam a esta máquina.
    #[serde(default)]
    pub token: Option<String>,
    #[serde(default)]
    pub device_name: Option<String>,
    #[serde(default)]
    pub peers: Vec<LinkPeer>,
    /// Dispositivo preferido quando o mesmo modelo existe em vários lugares.
    #[serde(default)]
    pub preferred_device: Option<String>,
}
fn listen() -> String {
    "0.0.0.0:7420".into()
}
impl Default for LinkCfg {
    fn default() -> Self {
        Self {
            listen: listen(),
            token: None,
            device_name: None,
            peers: vec![],
            preferred_device: None,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WorkspaceCfg {
    /// Pastas em que o agente trabalha sem pedir "fora da pasta", em qualquer conversa
    #[serde(default)]
    pub trusted_dirs: Vec<String>,
    /// Pasta principal das conversas novas (vazio = onde o IAM foi aberto)
    #[serde(default)]
    pub default_dir: Option<String>,
    /// Restringe também a LEITURA às pastas liberadas (ler fora delas pede permissão)
    #[serde(default)]
    pub restrict: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PermissionsCfg {
    /// Padrões liberados sem perguntar. Ex.: "bash:git status*", "write:src/**", "web_fetch:*"
    #[serde(default)]
    pub allow: Vec<String>,
    /// Padrões sempre negados. Ex.: "bash:rm -rf /*"
    #[serde(default)]
    pub deny: Vec<String>,
    /// Modo autônomo: o que roda direto (allow), pede autorização (ask) ou é bloqueado (deny), por classe de ação
    #[serde(default)]
    pub autonomo: crate::permissions::ActPolicy,
    /// Segundos esperando uma autorização antes de negar e seguir sem ela (0 = espera sempre)
    #[serde(default = "wait_s")]
    pub wait_s: u64,
    /// No modo Livre, ainda pergunta antes de mexer no sistema (desligar, registro, matar processos)
    #[serde(default = "yes")]
    pub yolo_asks_system: bool,
}
fn wait_s() -> u64 {
    300
}
impl Default for PermissionsCfg {
    fn default() -> Self {
        PermissionsCfg {
            allow: vec![],
            deny: vec![],
            autonomo: Default::default(),
            wait_s: wait_s(),
            yolo_asks_system: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    #[serde(default = "default_provider")]
    pub default_provider: String,
    /// Vazio = primeiro modelo carregado no provedor.
    #[serde(default)]
    pub default_model: String,
    #[serde(default = "ctx")]
    pub context_window: usize,
    #[serde(default = "turns")]
    pub max_turns: usize,
    /// Fração da janela de contexto em que a compactação automática começa (0.3 a 0.9).
    /// O `ensure_fits` continua garantindo que o pedido nunca passe da janela.
    #[serde(default = "compact_at")]
    pub compact_at: f32,
    #[serde(default = "temp")]
    pub temperature: f32,
    /// ask | auto-edit | yolo | plan
    #[serde(default = "ask")]
    pub permission_mode: String,
    /// Também carrega skills/agentes/plugins de ~/.claude e ./.claude
    #[serde(default = "yes")]
    pub compat_claude: bool,
    /// Conjunto de ferramentas: auto (core com contexto < 16k) | core | full
    #[serde(default = "auto_s")]
    pub tool_profile: String,
    /// native = tool calling da API; xml = <tool_call>{json}</tool_call> no texto (modelos sem suporte)
    #[serde(default = "native")]
    pub tool_format: String,
    #[serde(default)]
    pub providers: BTreeMap<String, ProviderCfg>,
    /// Gauss8D local via invram-run (opcional; ligado/desligado nas configurações)
    #[serde(default)]
    pub gauss8d: Gauss8dCfg,
    /// Atalho de modelo + pré-prompt para alternar chat uncensored e contexto longo
    #[serde(default)]
    pub uncensored: UncensoredCfg,
    #[serde(default)]
    pub web: WebCfg,
    #[serde(default)]
    pub browser: BrowserCfg,
    #[serde(default)]
    pub github: GithubCfg,
    #[serde(default)]
    pub link: LinkCfg,
    #[serde(default)]
    pub permissions: PermissionsCfg,
    /// Pastas de trabalho: confiáveis (liberadas em todas as conversas), pasta padrão e restrição
    #[serde(default)]
    pub workspace: WorkspaceCfg,
    #[serde(default)]
    pub models: ModelsCfg,
    /// Idioma das respostas e da interface: "pt-BR", "en", "es"... ou "auto" (segue o usuário)
    #[serde(default = "lang")]
    pub language: String,
    /// Pré-prompt padrão: nome de um arquivo em ~/.iam/prompts (sem .md) ou texto direto
    #[serde(default = "padrao")]
    pub system_prompt: String,
    /// Instruções extras anexadas a todo prompt de sistema
    #[serde(default)]
    pub extra_instructions: String,
    #[serde(default)]
    pub ui: UiCfg,
    #[serde(default)]
    pub logging: LogCfg,
    /// Papéis de modelos: visão, rápido (resumos) e subagentes. Vários podem ficar carregados ao mesmo tempo.
    #[serde(default)]
    pub roles: RolesCfg,
    /// Configurações por modelo (o primeiro preset cujo `match` casar com o id do modelo vence)
    #[serde(default)]
    pub model_presets: Vec<ModelPreset>,
    /// OCR de PDFs escaneados
    #[serde(default)]
    pub ocr: crate::ocr::OcrCfg,
    /// Conectores MCP desativados (por nome), de qualquer origem
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mcp_disabled: Vec<String>,
    /// RAG: tokens máximos de trechos de notebook juntados a cada pergunta (limitado também a 40% do espaço livre)
    #[serde(default = "nb_tokens")]
    pub notebook_tokens: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RolesCfg {
    /// Modelo com visão usado para imagens quando o principal não enxerga. Ex.: "gguf:gemma-4-12B", "lmstudio::google/gemma-4-12b"
    #[serde(default)]
    pub vision: Option<String>,
    /// Modelo leve para resumos/compactação de contexto
    #[serde(default)]
    pub fast: Option<String>,
    /// Modelo padrão dos subagentes (vazio = o mesmo do agente principal)
    #[serde(default)]
    pub subagent: Option<String>,
    /// Descreve automaticamente imagens citadas na mensagem usando o modelo de visão
    #[serde(default = "yes")]
    pub auto_describe_images: bool,
    /// Liga/desliga a visão como um todo: false = nenhum mmproj é carregado, imagens não são analisadas
    /// e a ferramenta vision some da lista (economiza memória e contexto)
    #[serde(default = "yes")]
    pub vision_enabled: bool,
    /// Modelo de embeddings para os notebooks (RAG). Ex.: gguf:nomic-embed-text-v1.5, ollama::bge-m3,
    /// lmstudio::text-embedding-nomic-embed-text-v1.5. Sem ele, a busca usa só palavras-chave (BM25).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub embedding: Option<String>,
}
impl Default for RolesCfg {
    fn default() -> Self {
        Self {
            vision: None,
            fast: None,
            subagent: None,
            auto_describe_images: true,
            vision_enabled: true,
            embedding: None,
        }
    }
}

fn lang() -> String {
    "pt-BR".into()
}
fn padrao() -> String {
    "padrao".into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiCfg {
    /// dark | light
    #[serde(default = "dark")]
    pub theme: String,
    #[serde(default = "accent")]
    pub accent: String,
    #[serde(default = "font")]
    pub font_size: u32,
    #[serde(default = "yes")]
    pub show_reasoning: bool,
    #[serde(default = "yes")]
    pub show_tool_output: bool,
    /// Mostra RAM/VRAM e tokens/s na barra de status
    #[serde(default = "yes")]
    pub show_stats: bool,
}
fn dark() -> String {
    "dark".into()
}
fn accent() -> String {
    // vazio = âmbar do tema
    String::new()
}
fn font() -> u32 {
    14
}
impl Default for UiCfg {
    fn default() -> Self {
        Self {
            theme: dark(),
            accent: accent(),
            font_size: font(),
            show_reasoning: true,
            show_tool_output: true,
            show_stats: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogCfg {
    /// off | info | debug (debug grava prompts e respostas completos)
    #[serde(default = "info")]
    pub level: String,
    /// Dias de logs mantidos
    #[serde(default = "keep")]
    pub keep_days: u32,
}
fn info() -> String {
    "info".into()
}
fn keep() -> u32 {
    14
}
impl Default for LogCfg {
    fn default() -> Self {
        Self {
            level: info(),
            keep_days: keep(),
        }
    }
}

/// Configuração de um modelo: parâmetros de geração, carregamento e speculative decoding.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ModelPreset {
    /// Glob sobre o id do modelo, sem diferenciar maiúsculas. Ex.: "*qwen3.6*", "gguf:*coder*", "gpt-oss*"
    #[serde(rename = "match")]
    pub pattern: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_length: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_p: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_k: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_p: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeat_penalty: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<i64>,
    /// Camadas na GPU (llama-server -ngl): -1 automático, 0 só RAM/CPU, N camadas, 999 todas
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu_layers: Option<i32>,
    /// MoE: camadas cujos experts ficam na RAM/CPU (--n-cpu-moe N). -1 = todos os experts na RAM (--cpu-moe)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_moe: Option<i32>,
    /// Visão do próprio modelo (mmproj): true = carrega e usa este modelo para imagens,
    /// false = não carrega, ausente = automático (só carrega se não houver roles.vision)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vision: Option<bool>,
    /// No modo automático, VRAM a deixar livre em MB (--fit-target). Padrão do llama-server: 1024
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vram_margin_mb: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flash_attention: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threads: Option<u32>,
    /// Modelo de rascunho para speculative decoding (id no LM Studio, ou gguf:nome / caminho no llama-server)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft_max: Option<u32>,
    /// Pré-prompt específico deste modelo (nome em ~/.iam/prompts ou texto)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_prompt: Option<String>,
    /// native | xml
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_format: Option<String>,
    /// auto | core | full
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_profile: Option<String>,
    /// Campos extras enviados no corpo da requisição (ex.: { reasoning_effort = "high" })
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extra_body: Option<toml::Table>,
    /// Tamanho do lote de avaliação (-b)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch_size: Option<u32>,
    /// Lote físico (-ub)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ubatch_size: Option<u32>,
    /// Previsões simultâneas (--parallel); sobrepõe models.parallel
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parallel: Option<u32>,
    /// KV cache unificado entre os slots (--kv-unified)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kv_unified: Option<bool>,
    /// Checkpoints de contexto (--ctx-checkpoints), úteis em modelos híbridos/SWA
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ctx_checkpoints: Option<u32>,
    /// Frequência base do RoPE (--rope-freq-base)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rope_freq_base: Option<f32>,
    /// Escala de frequência do RoPE (--rope-freq-scale)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rope_freq_scale: Option<f32>,
    /// KV cache na GPU (false = --no-kv-offload)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kv_offload: Option<bool>,
    /// Usar mmap (false = lê o arquivo inteiro na RAM)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mmap: Option<bool>,
    /// Manter o modelo na memória (mlock: o sistema não joga para o disco)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mlock: Option<bool>,
    /// Carregamento de tensores sob demanda: auto | on | off (--lazy-mode)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lazy_mode: Option<String>,
    /// MoE: experts usados por token (sobrepõe o valor do modelo)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub experts_used: Option<u32>,
    /// Quantização do cache K: f16 | q8_0 | q4_0 …
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_type_k: Option<String>,
    /// Quantização do cache V: f16 | q8_0 | q4_0 …
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_type_v: Option<String>,
    /// Arquivo .jinja com o chat template (sobrepõe o do modelo)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_template_file: Option<String>,
    /// Descartar o início da conversa quando o contexto enche (--context-shift)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_shift: Option<bool>,
    /// Raciocínio: on | off | auto (envia enable_thinking ao template)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<String>,
    /// Orçamento de raciocínio do llama-server: -1 sem limite, 0 desliga
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_budget: Option<i32>,
    /// Penalidade de presença
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub presence_penalty: Option<f32>,
    /// Penalidade de frequência
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frequency_penalty: Option<f32>,
    /// Saída estruturada: JSON Schema que a resposta deve seguir
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub json_schema: Option<String>,
    /// Argumentos extras do llama-server só para este modelo, somados a models.extra_args.
    /// Ex.: ["-ot", "per_layer_token_embd=CPU", "-ctk", "q8_0", "-ctv", "q8_0"]
    /// Opções longas (--x) que o llama-server instalado não conhece são ignoradas com aviso no log.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub server_args: Vec<String>,
}

impl Config {
    pub fn preset_for(&self, model: &str) -> ModelPreset {
        let low = model.to_lowercase();
        for p in &self.model_presets {
            let ok = globset::GlobBuilder::new(&p.pattern.to_lowercase())
                .build()
                .map(|g| g.compile_matcher().is_match(&low))
                .unwrap_or(false)
                || low.contains(&p.pattern.to_lowercase());
            if ok {
                return p.clone();
            }
        }
        ModelPreset::default()
    }
    /// Altera o preset que vale para o modelo (o primeiro que casa) ou cria um só para ele.
    pub fn update_preset_for(&mut self, model: &str, f: impl FnOnce(&mut ModelPreset)) {
        let current = self.preset_for(model).pattern;
        if let Some(p) = self
            .model_presets
            .iter_mut()
            .find(|p| !current.is_empty() && p.pattern == current)
        {
            f(p);
            return;
        }
        let mut p = ModelPreset {
            pattern: model.to_string(),
            ..Default::default()
        };
        f(&mut p);
        self.model_presets.insert(0, p);
    }
    /// Modelo que analisa imagens quando o principal é `main`. None = visão desligada.
    pub fn vision_model_for(&self, main: &str) -> Option<String> {
        if !self.roles.vision_enabled {
            return None;
        }
        match self.preset_for(main).vision {
            Some(true) if !main.is_empty() => Some(main.to_string()),
            Some(false) => self.roles.vision.clone(),
            _ => self
                .roles
                .vision
                .clone()
                .or_else(|| (!main.is_empty()).then(|| main.to_string())),
        }
    }
    pub fn ctx_for(&self, model: &str) -> usize {
        self.preset_for(model)
            .context_length
            .unwrap_or(self.context_window)
    }
    /// Janela efetiva para um provider. O Gauss8D usa sua própria janela
    /// (a menos que um preset do modelo defina `context_length`).
    pub fn context_for(&self, model: &str, provider: &str) -> usize {
        if provider == "gauss8d" && self.preset_for(model).context_length.is_none() {
            return self.gauss8d.context_length.max(1024);
        }
        self.ctx_for(model)
    }
    /// Penalidade de presença efetiva: preset do modelo > padrão do Gauss8D.
    pub fn presence_penalty_for(&self, model: &str, provider: &str) -> Option<f32> {
        self.preset_for(model).presence_penalty.or_else(|| {
            (provider == "gauss8d").then_some(self.gauss8d.presence_penalty)
        })
    }
    pub fn tool_format_for(&self, model: &str) -> String {
        self.preset_for(model)
            .tool_format
            .unwrap_or_else(|| self.tool_format.clone())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelsCfg {
    /// Pastas com arquivos .gguf (layout LM Studio publisher/repo/arquivo.gguf ou solto)
    #[serde(default)]
    pub gguf_dirs: Vec<String>,
    /// Pastas de modelos do Ollama (com manifests/ e blobs/). Vazio = ~/.ollama/models e $OLLAMA_MODELS
    #[serde(default)]
    pub ollama_dirs: Vec<String>,
    /// Caminho do executável llama-server (llama.cpp). Vazio = procura no PATH e em ~/.iam/bin
    #[serde(default)]
    pub llama_server: Option<String>,
    #[serde(default = "gguf_port")]
    pub gguf_port: u16,
    /// Camadas na GPU (-ngl). -1 = automático (llama-server --fit decide pelo que cabe na VRAM), 999 = todas
    #[serde(default = "ngl")]
    pub gpu_layers: i32,
    /// Slots do llama-server (--parallel). 1 economiza memória; 0 = padrão do llama-server
    #[serde(default = "one")]
    pub parallel: u32,
    /// Não carrega o mmproj do modelo principal quando roles.vision está definido (economiza 1-2 GB)
    #[serde(default = "yes")]
    pub skip_mmproj_with_vision_role: bool,
    /// Contexto usado ao subir um GGUF (0 = usar context_window)
    #[serde(default)]
    pub gguf_ctx: usize,
    /// Máximo de GGUFs carregados ao mesmo tempo no llama-server (um processo por modelo)
    #[serde(default = "max_loaded")]
    pub max_loaded: usize,
    /// Modo de carregamento do llama-server: auto | none (sem mmap, melhor para disco lento/rede) | mmap | mlock
    #[serde(default)]
    pub load_mode: Option<String>,
    /// Pasta onde `iam models download` salva os GGUF (padrão: primeira de gguf_dirs)
    #[serde(default)]
    pub download_dir: Option<String>,
    /// Argumentos extras para o llama-server (ex.: ["--flash-attn", "on"])
    #[serde(default)]
    pub extra_args: Vec<String>,
}
fn max_loaded() -> usize {
    2
}
fn gguf_port() -> u16 {
    8089
}
fn ngl() -> i32 {
    -1
}
fn one() -> u32 {
    1
}
impl Default for ModelsCfg {
    fn default() -> Self {
        Self {
            gguf_dirs: vec![],
            ollama_dirs: vec![],
            llama_server: None,
            gguf_port: gguf_port(),
            gpu_layers: ngl(),
            parallel: one(),
            skip_mmproj_with_vision_role: yes(),
            gguf_ctx: 0,
            extra_args: vec![],
            download_dir: None,
            max_loaded: max_loaded(),
            load_mode: None,
        }
    }
}

/// Resolve chaves no formato "env:NOME_DA_VARIAVEL".
pub fn resolve_key(k: &Option<String>) -> Option<String> {
    match k.as_deref() {
        Some(s) if s.starts_with("env:") => std::env::var(&s[4..]).ok().filter(|v| !v.is_empty()),
        Some(s) if !s.is_empty() => Some(s.to_string()),
        _ => None,
    }
}

fn default_provider() -> String {
    "lmstudio".into()
}
fn ctx() -> usize {
    32768
}
fn turns() -> usize {
    60
}
fn compact_at() -> f32 {
    0.7
}
fn temp() -> f32 {
    0.3
}
fn ask() -> String {
    "ask".into()
}
fn auto_s() -> String {
    "auto".into()
}
fn native() -> String {
    "native".into()
}

impl Default for Config {
    fn default() -> Self {
        let mut providers = BTreeMap::new();
        providers.insert(
            "lmstudio".into(),
            ProviderCfg {
                base_url: "http://localhost:1234/v1".into(),
                api_key: Some("lm-studio".into()),
                kind: "lmstudio".into(),
                enabled: true,
            },
        );
        providers.insert(
            "ollama".into(),
            ProviderCfg {
                base_url: "http://localhost:11434/v1".into(),
                api_key: Some("ollama".into()),
                kind: "ollama".into(),
                enabled: true,
            },
        );
        providers.insert(
            "llamacpp".into(),
            ProviderCfg {
                base_url: "http://localhost:8080/v1".into(),
                api_key: None,
                kind: "openai".into(),
                enabled: false,
            },
        );
        // Provedores pagos: só ficam ativos se a variável de ambiente da chave existir.
        let cloud = [
            (
                "anthropic",
                "https://api.anthropic.com/v1",
                "ANTHROPIC_API_KEY",
                "anthropic",
            ),
            (
                "openai",
                "https://api.openai.com/v1",
                "OPENAI_API_KEY",
                "openai",
            ),
            (
                "gemini",
                "https://generativelanguage.googleapis.com/v1beta/openai",
                "GEMINI_API_KEY",
                "openai",
            ),
            (
                "deepseek",
                "https://api.deepseek.com/v1",
                "DEEPSEEK_API_KEY",
                "openai",
            ),
            (
                "kimi",
                "https://api.moonshot.ai/v1",
                "MOONSHOT_API_KEY",
                "openai",
            ),
            (
                "openrouter",
                "https://openrouter.ai/api/v1",
                "OPENROUTER_API_KEY",
                "openai",
            ),
            (
                "groq",
                "https://api.groq.com/openai/v1",
                "GROQ_API_KEY",
                "openai",
            ),
            (
                "mistral",
                "https://api.mistral.ai/v1",
                "MISTRAL_API_KEY",
                "openai",
            ),
            ("xai", "https://api.x.ai/v1", "XAI_API_KEY", "openai"),
        ];
        for (name, url, env, kind) in cloud {
            providers.insert(
                name.into(),
                ProviderCfg {
                    base_url: url.into(),
                    api_key: Some(format!("env:{env}")),
                    kind: kind.into(),
                    enabled: true,
                },
            );
        }
        Self {
            default_provider: default_provider(),
            default_model: String::new(),
            context_window: ctx(),
            max_turns: turns(),
            compact_at: compact_at(),
            temperature: temp(),
            permission_mode: ask(),
            compat_claude: true,
            tool_format: native(),
            tool_profile: auto_s(),
            providers,
            gauss8d: Gauss8dCfg::default(),
            uncensored: UncensoredCfg::default(),
            web: WebCfg {
                search_engine: ddg(),
                ..Default::default()
            },
            browser: BrowserCfg::default(),
            github: GithubCfg::default(),
            link: LinkCfg::default(),
            models: ModelsCfg::default(),
            language: lang(),
            system_prompt: padrao(),
            extra_instructions: String::new(),
            ui: UiCfg::default(),
            logging: LogCfg::default(),
            roles: RolesCfg::default(),
            notebook_tokens: nb_tokens(),
            mcp_disabled: vec![],
            ocr: Default::default(),
            model_presets: vec![
                ModelPreset {
                    pattern: "*gpt-oss*".into(),
                    temperature: Some(1.0),
                    top_p: Some(1.0),
                    extra_body: Some(toml::toml! { reasoning_effort = "medium" }),
                    ..Default::default()
                },
                ModelPreset {
                    pattern: "*qwen3*coder*".into(),
                    temperature: Some(0.7),
                    top_p: Some(0.8),
                    top_k: Some(20),
                    repeat_penalty: Some(1.05),
                    ..Default::default()
                },
                ModelPreset {
                    pattern: "*qwen3*".into(),
                    temperature: Some(0.6),
                    top_p: Some(0.95),
                    top_k: Some(20),
                    min_p: Some(0.0),
                    ..Default::default()
                },
                ModelPreset {
                    pattern: "*gemma*".into(),
                    temperature: Some(1.0),
                    top_p: Some(0.95),
                    top_k: Some(64),
                    ..Default::default()
                },
            ],
            workspace: WorkspaceCfg::default(),
            permissions: PermissionsCfg {
                allow: vec![
                    "bash:git status*".into(),
                    "bash:git diff*".into(),
                    "bash:git log*".into(),
                    "bash:ls*".into(),
                    "bash:dir*".into(),
                    "bash:cargo check*".into(),
                    "bash:cargo build*".into(),
                    "bash:cargo test*".into(),
                ],
                deny: vec![
                    "bash:rm -rf /*".into(),
                    "bash:format *".into(),
                    "bash:del /s /q C:\\*".into(),
                ],
                ..Default::default()
            },
        }
    }
}

/// Diretório global do IAM (~/.iam ou $IAM_HOME).
pub fn iam_home() -> PathBuf {
    if let Ok(p) = std::env::var("IAM_HOME") {
        return PathBuf::from(p);
    }
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".iam")
}

pub fn claude_home() -> Option<PathBuf> {
    dirs::home_dir().map(|h| h.join(".claude"))
}

/// Pastas onde procurar recursos (skills, agents, commands, plugins), da mais geral para a mais específica.
pub fn resource_roots(cfg: &Config, cwd: &Path) -> Vec<PathBuf> {
    let mut v = vec![iam_home()];
    if cfg.compat_claude {
        if let Some(c) = claude_home() {
            v.push(c);
        }
    }
    if cfg.compat_claude {
        v.push(cwd.join(".claude"));
    }
    v.push(cwd.join(".iam"));
    v
}

impl Config {
    pub fn path() -> PathBuf {
        iam_home().join("config.toml")
    }

    pub fn load(cwd: &Path) -> Result<Self> {
        let p = Self::path();
        let mut cfg: Config = if p.exists() {
            let s = std::fs::read_to_string(&p)?;
            toml::from_str(&s).with_context(|| format!("erro ao ler {}", p.display()))?
        } else {
            Config::default()
        };
        // sobreposição por projeto
        let proj = cwd.join(".iam").join("config.toml");
        if proj.exists() {
            let s = std::fs::read_to_string(&proj)?;
            let over: toml::Value = toml::from_str(&s)?;
            let mut base = toml::Value::try_from(&cfg)?;
            merge(&mut base, over);
            cfg = base.try_into()?;
        }
        if let Ok(p) = std::env::var("IAM_SYSTEM_PROMPT") {
            cfg.system_prompt = p;
        }
        if cfg.github.token.is_none() {
            cfg.github.token = std::env::var("GITHUB_TOKEN")
                .ok()
                .or_else(|| std::env::var("GH_TOKEN").ok());
        }
        cfg.gauss8d.normalize();
        cfg.uncensored.normalize();
        Ok(cfg)
    }

    /// Só o ~/.iam/config.toml, sem a sobreposição do projeto (para gravar sem misturar as duas).
    pub fn load_global() -> Result<Self> {
        let p = Self::path();
        let mut cfg = if p.exists() {
            toml::from_str(&std::fs::read_to_string(&p)?)
                .with_context(|| format!("erro ao ler {}", p.display()))?
        } else {
            Config::default()
        };
        cfg.gauss8d.normalize();
        cfg.uncensored.normalize();
        Ok(cfg)
    }
    pub fn save(&self) -> Result<()> {
        let p = Self::path();
        std::fs::create_dir_all(p.parent().unwrap())?;
        std::fs::write(&p, toml::to_string_pretty(self)?)?;
        Ok(())
    }
}

fn merge(base: &mut toml::Value, over: toml::Value) {
    match (base, over) {
        (toml::Value::Table(b), toml::Value::Table(o)) => {
            for (k, v) in o {
                match b.get_mut(&k) {
                    Some(bv) => merge(bv, v),
                    None => {
                        b.insert(k, v);
                    }
                }
            }
        }
        (b, o) => *b = o,
    }
}
