//! Tipos compartilhados: mensagens no formato OpenAI (usado por LM Studio, Ollama, llama.cpp, vLLM).

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    System,
    User,
    Assistant,
    Tool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    #[serde(rename = "type", default = "default_fn")]
    pub kind: String,
    pub function: FunctionCall,
}

fn default_fn() -> String {
    "function".into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FunctionCall {
    pub name: String,
    pub arguments: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Message {
    pub role: Role,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<Vec<ToolCall>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl Message {
    pub fn system(s: impl Into<String>) -> Self {
        Self {
            role: Role::System,
            content: Some(s.into()),
            tool_calls: None,
            tool_call_id: None,
            name: None,
        }
    }
    pub fn user(s: impl Into<String>) -> Self {
        Self {
            role: Role::User,
            content: Some(s.into()),
            tool_calls: None,
            tool_call_id: None,
            name: None,
        }
    }
    pub fn assistant(s: impl Into<String>, calls: Option<Vec<ToolCall>>) -> Self {
        let s = s.into();
        Self {
            role: Role::Assistant,
            // alguns chat templates (llama.cpp --jinja) quebram com content ausente
            content: Some(s),
            tool_calls: calls,
            tool_call_id: None,
            name: None,
        }
    }
    pub fn tool(id: impl Into<String>, name: impl Into<String>, out: impl Into<String>) -> Self {
        Self {
            role: Role::Tool,
            content: Some(out.into()),
            tool_calls: None,
            tool_call_id: Some(id.into()),
            name: Some(name.into()),
        }
    }
    pub fn text(&self) -> &str {
        self.content.as_deref().unwrap_or("")
    }
}

/// Definição de ferramenta enviada ao modelo (JSON Schema).
#[derive(Debug, Clone, Serialize)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    pub parameters: Value,
}

impl ToolSpec {
    pub fn to_openai(&self) -> Value {
        serde_json::json!({
            "type": "function",
            "function": {
                "name": self.name,
                "description": self.description,
                "parameters": self.parameters,
            }
        })
    }
}

/// Eventos emitidos pelo loop do agente (consumidos pelo terminal ou pela UI web).
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AgentEvent {
    Text {
        delta: String,
    },
    Reasoning {
        delta: String,
    },
    ToolStart {
        id: String,
        name: String,
        args: String,
        agent: String,
    },
    ToolEnd {
        id: String,
        #[serde(default)]
        ms: u64,
        name: String,
        output: String,
        is_error: bool,
        agent: String,
    },
    Info {
        message: String,
    },
    /// pastas da conversa mudaram (ferramenta folders ou /pasta): principal e extras
    Folders {
        main: String,
        extra: Vec<String>,
    },
    /// progresso de uma operação longa (carregar modelo etc.), pct de 0 a 1
    Progress {
        label: String,
        pct: f64,
        phase: String,
    },
    Usage {
        prompt_tokens: u64,
        completion_tokens: u64,
        tokens_per_sec: f64,
        seconds: f64,
        context_window: u64,
        draft_accepted: Option<u64>,
        /// tempo até o primeiro token (s), lendo o prompt (ms), pensando (ms)
        ttft: f64,
        prompt_ms: f64,
        prompt_per_sec: f64,
        think_ms: u64,
        /// tokens reaproveitados do cache do llama-server
        #[serde(default)]
        cached_tokens: u64,
    },
    /// métricas ao vivo de uma chamada ao modelo (fase: prompt | thinking | writing | tool)
    Stats {
        phase: String,
        prompt_done: u64,
        prompt_total: u64,
        prompt_cache: u64,
        gen_tokens: u64,
        tps: f64,
        think_ms: u64,
        elapsed_ms: u64,
    },
    /// pedido de permissão (UI web responde em /api/answer)
    Approval {
        id: String,
        tool: String,
        detail: String,
        /// classe da ação (read, edit, create, delete, download, exec, send, system) e rótulo
        act: String,
        act_label: String,
        outside: bool,
        /// a que vale o "sempre nesta conversa" (comando ou pasta)
        scope: String,
        /// segundos até negar sozinho (0 = espera sempre)
        wait_s: u64,
    },
    /// pedido de permissão expirou sem resposta
    ApprovalTimeout {
        id: String,
    },
    /// pergunta ao usuário (ask_user)
    Question {
        id: String,
        question: String,
        options: Vec<String>,
    },
    Done,
    Error {
        message: String,
    },
}

/// Estimativa grosseira de tokens (4 chars/token) para compactação de contexto.
pub fn estimate_tokens(msgs: &[Message]) -> usize {
    msgs.iter()
        .map(|m| {
            m.text().len()
                + m.tool_calls
                    .as_ref()
                    .map(|c| c.iter().map(|t| t.function.arguments.len() + 20).sum())
                    .unwrap_or(0)
        })
        .sum::<usize>()
        / 4
}

pub fn truncate(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n…[truncado: {} de {} bytes]", &s[..end], end, s.len())
}
