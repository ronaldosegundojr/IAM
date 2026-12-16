---
name: modelos-locais
description: Ajuda a escolher, carregar e configurar LLMs locais (GGUF, LM Studio, Ollama, llama.cpp, LM Link). Use quando o usuário perguntar qual modelo usar, como rodar um GGUF ou como configurar provedores.
---

# Modelos locais

Comandos úteis (rode com `bash`):
- `iam models` lista modelos do LM Studio, Ollama, llama.cpp, provedores pagos e GGUFs do disco.
- `iam gguf scan` mostra cada GGUF com quantização, contexto máximo e se o template suporta ferramentas.
- `iam gguf serve <nome>` sobe um GGUF no llama-server (API OpenAI local).
- `iam link status` mostra LM Link (LM Studio) e dispositivos do IAM Link.

Escolha de modelo para agentes (tool calling):
- Prefira modelos instruct com template que suporta tools (Qwen3/3.5/3.6 Coder ou A3B, gpt-oss, Gemma 4, Mistral recentes).
- MoE "A3B" (ex.: 35B-A3B) roda rápido mesmo grande, desde que caiba na RAM+VRAM.
- Q4_K_M é o equilíbrio padrão; Q5/Q6 se sobrar memória; evite Q2/Q1 para código.
- Modelos "uncensored"/"heretic" tendem a seguir pior o formato de ferramentas; use para chat, não para agente.
- Se o modelo não chamar ferramentas direito, defina `tool_format = "xml"` no config.
- Para contexto longo, aumente `context_window` (e `models.gguf_ctx`) respeitando a VRAM.
