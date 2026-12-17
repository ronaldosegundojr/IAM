# IAM

**Harness local de agentes de IA — LLMs locais e pagos, skills, MCP, RAG e interface web.**

[![Build](https://github.com/ronaldosegundojr/IAM/actions/workflows/build.yml/badge.svg)](https://github.com/ronaldosegundojr/IAM/actions/workflows/build.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/Rust-2021-orange?logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![Platforms](https://img.shields.io/badge/Windows%20%7C%20Linux-4B5563?logo=windows&logoColor=white)](#instalação)

O **IAM** é um harness em Rust para conversar e trabalhar com agentes de IA usando **LLMs locais** (LM Studio, Ollama, llama.cpp e arquivos GGUF) e, quando você quiser, **modelos pagos** (Claude, ChatGPT, Gemini, DeepSeek, Kimi, OpenRouter, Groq, Mistral e xAI).

Ele usa o mesmo formato de skills, agentes, comandos, plugins e MCP do Claude Code — então arquivos de `~/.claude` também funcionam aqui — e traz chat no terminal, interface web, ferramentas reais (arquivos, terminal, web, navegador, GitHub, SQL e documentos), notebooks com RAG, memória e subagentes.

> **Status:** versão `0.1.0`, em desenvolvimento ativo. A interface e as APIs internas ainda podem mudar.

<p align="center">
  <img src="docs/screenshots/web-chat.png" alt="Tela inicial da interface web do IAM, com o olho em braille, sugestões de tarefas e o monitor de RAM/VRAM" width="960">
</p>

## Conteúdo

- [Visão geral](#visão-geral)
- [Arquitetura](#arquitetura)
- [Instalação](#instalação)
- [Primeiros passos](#primeiros-passos)
- [Modelos e provedores](#modelos-e-provedores)
- [Gauss8D](#gauss8d)
- [Modo Uncensored](#modo-uncensored)
- [Usar o Gauss8D em outros apps (API OpenAI)](#usar-o-gauss8d-em-outros-apps-api-openai)
- [Interface web](#interface-web)
- [Agente, ferramentas e permissões](#agente-ferramentas-e-permissões)
- [Documentos, planilhas e diagramas](#documentos-planilhas-e-diagramas)
- [Skills, agentes, comandos e plugins](#skills-agentes-comandos-e-plugins)
- [Conectores MCP](#conectores-mcp)
- [Notebooks (RAG) e memória](#notebooks-rag-e-memória)
- [Configuração e pastas](#configuração-e-pastas)
- [Logs e diagnóstico](#logs-e-diagnóstico)
- [Segurança e privacidade](#segurança-e-privacidade)
- [Desenvolvimento](#desenvolvimento)
- [Limitações conhecidas](#limitações-conhecidas)
- [Licença e créditos](#licença-e-créditos)

## Visão geral

O IAM foi feito para quem quer um agente de IA **na própria máquina**, com controle sobre o modelo, as ferramentas e os dados. Em vez de ser só um chat, ele executa tarefas: lê e edita arquivos, roda comandos, pesquisa na web, navega, consulta bancos, gera planilhas, apresentações, documentos, PDFs e diagramas, e revisa o resultado visualmente.

**Destaques**

- **Local por padrão.** Histórico, memória, notebooks, logs e configuração ficam em `~/.iam`. Você pode usar modelos locais ou conectar provedores pagos apenas quando fizer sentido.
- **Vários modelos.** GGUF pelo `llama-server`, LM Studio, Ollama, modelos de outras máquinas via IAM Link/LM Link e APIs pagas, com presets, papéis (visão, rápido, subagente), draft models e carregamento automático.
- **Gauss8D opcional.** Suporte ao Qwen4-35B-A3B Gauss8D via `invram-run`, com liga/desliga em Ajustes, janela própria (até 1M), status do runner e `presence_penalty` 1.0 para reduzir loops.
- **Agente com ferramentas de verdade.** Arquivos, terminal, web, navegador, desktop, GitHub, SQL, documentos, OCR, visão e geração de imagens de prévia.
- **Extensível no formato Claude Code.** Skills, agentes, comandos, plugins, MCP, `IAM.md`/`CLAUDE.md`/`AGENTS.md` e prompts de sistema.
- **RAG e memória.** Notebooks com busca híbrida, citações e OCR; memória global e por projeto; busca em conversas salvas.
- **Interface web local e chat no terminal.** Streaming, blocos de raciocínio, cartões de ferramenta, aprovações, anexos, prévia de documentos e monitor de RAM/VRAM.
- **Modo Uncensored.** Atalho na barra do chat para alternar entre um modelo de chat uncensored em GGUF e o Gauss8D de contexto longo, trocando modelo e pré-prompt de uma vez e liberando a VRAM entre os dois.
- **Permissões explícitas.** O IAM classifica cada ação e pergunta antes de editar, executar, baixar ou remover, conforme o modo escolhido.

Também fazem parte da experiência detalhes como os **bichinhos ASCII** (gato, baleia, raposa e robô), a cena inicial com o **olho em braille** ou a baleia, temas claro/escuro e tela de prévia de documentos.

> O IAM é um projeto independente. “Claude” e “Claude Code” são marcas da Anthropic; o IAM apenas usa um formato de recursos compatível. Veja [Licença e créditos](#licença-e-créditos).

## Arquitetura

O IAM é um binário único em Rust. A interface web é servida pelo próprio binário a partir de `assets/ui.html`; o estado local fica em `~/.iam`. O loop do agente monta o contexto (instruções, skills, memória, trechos de RAG e ferramentas), chama o modelo, executa ferramentas com aprovação quando necessário e repete até concluir a tarefa.

```mermaid
flowchart LR
    U[Usuário] --> CLI[Chat no terminal]
    U --> WEB[Interface web]
    CLI --> AG[Loop do agente]
    WEB --> AG
    AG <--> RES[Skills, agentes, comandos e plugins]
    AG <--> TOOLS[Ferramentas internas]
    AG <--> MCP[Servidores MCP e conectores]
    AG <--> MODELS[LM Studio, Ollama, llama.cpp, Gauss8D e APIs]
    AG <--> STATE[(~/.iam: sessões, memória, notebooks, logs)]
    TOOLS --> FILES[Arquivos, terminal, web, navegador, GitHub, SQL]
    TOOLS --> DOCS[Planilhas, apresentações, Word, PDFs e diagramas]
```

- **CLI e web** compartilham o mesmo núcleo de agente, ferramentas, permissões e recursos.
- **Provedores** conversam em formatos OpenAI-compatible, com suporte nativo à API da Anthropic e ao formato de ferramentas do llama.cpp.
- **Recursos** são carregados de `~/.iam`, `~/.claude`, `./.claude` e `./.iam`; plugins e MCP seguem o ecossistema Claude Code.
- **Estado local** inclui `config.toml`, `sessions`, `logs`, `memory.md`, `notebooks`, `browser-profile`, `skills`, `agents`, `commands`, `plugins` e `mcp.json`.

## Instalação

### Requisitos

- **Windows 10/11** ou **Linux** (o CI compila e testa em Windows e Ubuntu 22.04).
- **Rust stable** e ferramentas de compilação C++:
  - Windows: Visual Studio Build Tools com a carga “Desenvolvimento para desktop com C++”.
  - Linux: `build-essential` e `pkg-config`.
- **Opcionais**, para recursos específicos:
  - Python 3.10+ com `python-pptx`, `python-docx`, `openpyxl` e `Pillow` para geração de documentos;
  - LibreOffice para pré-visualizar PPTX/DOCX/XLSX/PDF;
  - Chrome ou Edge para navegador e exportação de diagramas em PNG/PDF;
  - Tesseract e PDFium para OCR de PDFs escaneados;
  - Node.js/npm, Git e `uv` para algumas skills e servidores MCP;
  - `llama-server` para rodar arquivos GGUF diretamente.

O comando `iam doctor` mostra o que já está disponível e o que falta; o agente também pode instalar dependências com sua confirmação (`check_environment` / `install_dependency`).

### Windows

```powershell
git clone https://github.com/ronaldosegundojr/IAM.git
cd IAM
powershell -ExecutionPolicy Bypass -File .\scripts\instalar.ps1
```

O instalador compila em modo release, copia o `iam.exe` para `%USERPROFILE%\.iam\bin`, adiciona essa pasta ao `PATH`, registra as pastas padrão do LM Studio e do Ollama (se existirem) e chama `iam init`. Se Rust ou as Build Tools não estiverem presentes, ele oferece instalar pelo `winget`. Também oferece baixar o `llama-server`, o PDFium e o Tesseract.

### Linux

```bash
git clone https://github.com/ronaldosegundojr/IAM.git
cd IAM
bash scripts/instalar.sh
```

O script compila, instala em `~/.iam/bin`, adiciona ao `~/.bashrc`, executa `iam init` e oferece baixar o `llama-server`, o PDFium e o Tesseract. O script foi pensado para Ubuntu/Debian; em outras distribuições, instale antes as ferramentas de compilação e os pacotes equivalentes.

### Manual

```bash
cargo build --release

# Linux
mkdir -p ~/.iam/bin
cp target/release/iam ~/.iam/bin/iam
~/.iam/bin/iam init

# Windows (PowerShell)
New-Item -ItemType Directory -Force "$env:USERPROFILE\.iam\bin" | Out-Null
Copy-Item .\target\release\iam.exe "$env:USERPROFILE\.iam\bin\iam.exe" -Force
& "$env:USERPROFILE\.iam\bin\iam.exe" init
```

Adicione `~/.iam/bin` ao `PATH` (ou `%USERPROFILE%\.iam\bin` no Windows) para usar `iam` de qualquer terminal.

### Binários e releases

O workflow [`.github/workflows/build.yml`](.github/workflows/build.yml) roda `cargo test --locked`, compila para Windows e Ubuntu e publica os artefatos `iam-windows-x64.exe` e `iam-linux-x64` na aba **Actions**. Uma tag `v*` também cria uma release com esses arquivos.

### Primeira execução

```bash
iam doctor
iam --help
```

`iam init` cria/garante a pasta `~/.iam` com configuração, skills, agentes, comandos, pré-prompts, plugin de exemplo e conectores MCP desativados. O IAM não baixa modelos automaticamente: aponte para um servidor local ou carregue um GGUF.

## Primeiros passos

1. **Descubra seus modelos:**

   ```bash
   iam models
   ```

   Com o LM Studio aberto, os modelos aparecem pelo provedor `lmstudio`. Com o Ollama rodando, use `ollama::<modelo>`. Arquivos GGUF podem ser carregados pelo próprio IAM, que sobe o `llama-server` quando necessário.

2. **Carregue um modelo local:**

   ```bash
   iam models load gguf:<nome-ou-trecho-do-arquivo> --ctx 32768
   ```

3. **Converse:**

   ```bash
   iam
   # ou uma execução única
   iam run "Resuma a arquitetura deste repositório"
   ```

4. **Abra a interface web:**

   ```bash
   iam serve --open
   ```

   Por padrão ela fica em `http://127.0.0.1:7421`. A interface é local e não tem autenticação: não a exponha diretamente à internet.

5. **Use um modelo pago, se quiser:**

   ```powershell
   # PowerShell
   $env:ANTHROPIC_API_KEY = "..."
   iam -m anthropic::claude-…
   ```

   ```bash
   # bash
   export ANTHROPIC_API_KEY="..."
   iam -m anthropic::claude-…
   ```

   As chaves ficam apenas no ambiente; nunca são gravadas no repositório.

## Modelos e provedores

| Onde | Exemplo | Observação |
|---|---|---|
| LM Studio | `-m lmstudio::qwen/qwen3-coder-30b` | Servidor local em `http://localhost:1234`; também enxerga modelos compartilhados pelo LM Link. |
| Ollama | `-m ollama::qwen3.6` | Servidor local em `http://127.0.0.1:11434`. |
| GGUF no disco | `-m gguf:Qwen3.6-35B-A3B-Q4_K_M` | O IAM sobe e gerencia um `llama-server` por modelo. |
| Gauss8D (`invram-run`) | `-m gauss8d::zero-engram` | Servidor local externo em `http://127.0.0.1:8088/v1`; o ID real aparece em Modelos; veja [Gauss8D](#gauss8d). |
| Outra máquina (IAM Link) | `-m qwen3-coder-30b@desktop` | A inferência roda na máquina remota; as ferramentas ficam na sua. |
| APIs pagas | `-m anthropic::claude-…`, `openai::…`, `gemini::…`, `deepseek::deepseek-chat`, `kimi::…` | Ativadas quando a variável de ambiente da chave existe. |

Variáveis de ambiente para provedores pagos: `ANTHROPIC_API_KEY`, `OPENAI_API_KEY`, `GEMINI_API_KEY`, `DEEPSEEK_API_KEY`, `MOONSHOT_API_KEY`, `OPENROUTER_API_KEY`, `GROQ_API_KEY`, `MISTRAL_API_KEY` e `XAI_API_KEY`. O Claude usa a API nativa da Anthropic; os demais usam o formato OpenAI.

### Comandos de modelos

```bash
iam models                              # provedores, GGUFs, dispositivos do Link
iam models ps                           # o que está carregado + RAM/VRAM
iam models load gguf:<modelo> --ctx 32768
iam models unload all
iam models search qwen3 coder           # busca GGUF no Hugging Face
iam models files <usuario>/<repo>
iam models download <usuario>/<repo> -q Q4_K_M --mmproj
iam models estimate gguf:<modelo> --ctx 65536
iam gguf scan                           # metadados do cabeçalho GGUF
iam gguf add-dir <pasta>                # registra uma pasta de modelos
iam system                              # CPU, RAM e VRAM
```

### Papéis e visão

O IAM pode usar modelos diferentes para funções diferentes:

```bash
iam models role vision gguf:<modelo-de-visao>
iam models role fast   gguf:<modelo-pequeno>
iam models role subagent ollama::<modelo>
```

Quando uma mensagem cita uma imagem (anexo, caminho ou print do navegador), o IAM carrega o modelo de visão, descreve a imagem e entrega o texto ao modelo principal. A ferramenta `vision` permite perguntas específicas sobre uma imagem. O `mmproj` que estiver na mesma pasta do GGUF é carregado automaticamente; a visão pode ser desligada por modelo (`vision = false`), em Ajustes ou com `/vision off`.

### Presets, contexto e draft models

```bash
iam models preset "*qwen*" context_length=32768 temperature=0.6 tool_profile="full"
iam models preset "*qwen*" draft_model=gguf:<modelo-rascunho> draft_max=16
```

Presets casam por glob com o nome do modelo e gravam opções como `context_length`, `server_args`, `tool_profile` (`auto`, `core` ou `full`), temperatura, top-k/p, min-p, penalidades, `max_tokens`, `seed`, camadas na GPU, Flash Attention, threads, `max_loaded`, `system_prompt`, `tool_format` (`native` ou `xml`) e `extra_body`. Um draft model (decodificação especulativa) pode ser usado no LM Studio e no `llama-server`; os tokens aceitos aparecem na barra de status e nos logs.

- Em contextos menores que 16k, o IAM usa o perfil **core**: menos ferramentas, descrições curtas e lista de skills só com nomes. Para forçar, use `tool_profile = "core"` ou `"full"`.
- Com `roles.vision` definido, o modelo principal não carrega o próprio `mmproj`.
- Opções longas desconhecidas do `llama-server` instalado são ignoradas e anotadas no log.

### Contexto: tamanho, uso e limpeza

- `/context` mostra o que está usando a janela (instruções, ferramentas, histórico, reserva de resposta).
- `/context 65536` (ou `/context 64k`) grava a nova janela no preset e recarrega o modelo no próximo envio.
- `/compact` resume o histórico; `/clear` apaga a conversa.
- A compactação automática ocorre ao passar de `compact_at` (padrão `0.7` = 70% da janela) e preserva o pedido original e as mensagens recentes.
- Saídas de ferramentas são cortadas pelo início e pelo fim para caber no espaço disponível; antes de cada envio, o IAM compacta e encurta o contexto em vez de estourar a janela.
- Para tarefas longas, grave estado em arquivos, use `todo_write` e prefira anexar documentos extensos como notebooks (RAG).

### GPU, RAM e carregamento

Na aba **Modelos**, cada GGUF tem um painel de carregamento: automático (o `llama-server` decide pela VRAM livre), tudo na GPU, só RAM ou personalizado, com número de camadas na GPU e, em modelos MoE, quantas camadas mantêm os experts na RAM. A escolha fica no preset do modelo. Também é possível definir no chat:

```bash
iam models load gguf:<modelo> --gpu 30 --cpu-moe 12
iam models load gguf:<modelo> --gpu auto
iam models load gguf:<modelo> --gpu cpu
iam models load gguf:<modelo> --vision off
```

`models.max_loaded` (padrão 2) limita quantos modelos ficam residentes; quando falta memória, o menos usado é descarregado. Com `models.gpu_layers = -1` (padrão), o `llama-server` decide quantas camadas cabem via `--fit`. Modelos em disco lento podem usar `[models] load_mode = "none"` para leitura sequencial sem mmap.

### IAM Link e LM Link

- **LM Link (LM Studio):** modelos de outras máquinas ligadas pelo LM Link aparecem no `localhost:1234`; o provedor `lmstudio` já os enxerga. `iam link lms enable|status|set-preferred-device …` repassa comandos para o `lms link`.
- **IAM Link:** compartilha todos os modelos de uma máquina (LM Studio, Ollama, GGUF) com outras, protegido por token. Foi pensado para rodar sobre uma tailnet Tailscale/Headscale.

```bash
# na máquina com GPU
iam link serve                    # gera token e escuta em 0.0.0.0:7420
# na outra máquina
iam link add desktop http://desktop.sua-tailnet:7420 --token iam_xxx
iam link prefer desktop
iam -m qwen3-coder-30b@desktop
iam link status
```

As ferramentas (arquivos, terminal, navegador) rodam na máquina onde você está; só a inferência vai para a máquina remota.

## Gauss8D

O IAM pode usar o **Qwen4-35B-A3B Gauss8D** da [InVRAM Labs](https://huggingface.co/InVRAM-Labs/Qwen4-35B-A3B-Gauss8D-12GB-1M) como um provider local opcional. É um MoE de 35B parâmetros quantizado em `.g8d` para rodar em uma única GPU de 12 GB; a model card informa contexto de até 1M tokens e desempenho de agente na faixa de 50/50 no AgentSmoke-50 (edição Full-Engram).

O IAM **não implementa o runtime do modelo**: ele conecta a um servidor `invram-run` que fala a API OpenAI (`/v1/chat/completions` e `/v1/models`) e a API Anthropic (`/v1/messages`). A integração, o liga/desliga, o status e o **início/parada do runner** ficam em **Ajustes › Gauss8D**; o IAM pode iniciar, parar e reiniciar o runner pelos botões (ou no auto-start ao abrir o servidor web do IAM), com comandos configuráveis. O endpoint padrão é `http://127.0.0.1:8088/v1`. O ID do modelo é o que o runner anuncia em `/v1/models`; no `invram-run 0.2.4` com o `--model-name` padrão ele costuma ser o nome da pasta (`zero-engram` ou `full-engram`), e o IAM mostra o ID real em **Modelos**.

> **Requisitos e hardware.** O `invram-run` distribui binários CUDA para **Linux x86_64** (`sm_70`–`sm_120`), então no Windows é preciso usar **WSL2 ou Docker** — não há wheel nativo para Windows. Uma RTX 2060 12 GB (`sm_75`) atende ao requisito de GPU; 32 GB de RAM são suficientes para a edição Zero-Engram. **Atenção à VRAM livre:** o boot do modelo ocupa cerca de **10,76 GiB** e o pico chega a ~11,98 GB; em Windows com o monitor ligado na GPU, o desktop e apps podem consumir 1–2 GB. Antes de testar, feche jogos/browsers com aceleração de GPU e, se possível, use a iGPU do Ryzen 5 5600G para o vídeo. A edição Full-Engram usa +10,56 GB de RAM de CPU (tabela de engram), por isso pede mais memória dedicada ao WSL; com 24 GB alocados ao WSL, **Zero e Full carregaram e responderam em 512K e 768K; a Zero também em 500K** nesta máquina (RTX 2060 12 GB, 32 GB de RAM). Para 1M, prefira a Zero-Engram e verifique a memória do WSL.

> **GGUF não é compatível com o `invram-run`.** O runner carrega checkpoints **`.g8d`** do Gauss8D; ele não aceita arquivos `.gguf` do llama.cpp/LM Studio, e não há conversão pública suportada de GGUF para `.g8d`. Seu Qwen4 2-bit uncensored em GGUF (por exemplo, o Cloudroom) continua sendo usado normalmente pelo IAM pelo caminho `gguf:`/`llama-server`; para ter o 1M em 12 GB é preciso baixar uma das edições oficiais do Gauss8D, que são derivadas do `Qwen/Qwen4-35B-A3B` e não de fine-tunes uncensored. Com 32 GB de RAM, comece pela **Zero-Engram** (~11,2 GB de download, 0 MB de engram); a **Full-Engram** usa o mesmo tipo de checkpoint e acrescenta ~9,8 GB de engram.

> **Por que WSL?** O `invram-run` só publica wheels Linux (`manylinux_2_28`) com kernels CUDA compilados para Linux e usa o driver NVIDIA do Windows através do WSL2. Não existe runner nativo para Windows; o Docker Desktop no Windows também roda sobre WSL2. O WSL2 enxerga os discos do Windows em `/mnt/<letra>` — por exemplo, `H:\Gauss8D\zero-engram` vira `/mnt/h/Gauss8D/zero-engram` —, então os pesos podem ficar no `H:` sem duplicar. Se o disco da distro WSL estiver ausente, é preciso recriar/reinstalar a distro ou usar Docker Desktop (que depende do WSL2).

> **Se a distro WSL quebrou** (por exemplo, `ext4.vhdx` ausente, `ERROR_PATH_NOT_FOUND`): o disco daquela distro não pode ser restaurado se o arquivo não existe; os dados dela estão perdidos. O caminho mais seguro é **criar uma distro nova** sem mexer na quebrada:
>
> ```powershell
> curl.exe -L -o H:\WSL\ubuntu-base-24.04.4-base-amd64.tar.gz https://cdimage.ubuntu.com/ubuntu-base/releases/24.04/release/ubuntu-base-24.04.4-base-amd64.tar.gz
> wsl --import IAM-Gauss8D H:\WSL\IAM-Gauss8D H:\WSL\ubuntu-base-24.04.4-base-amd64.tar.gz --version 2
> wsl --set-default IAM-Gauss8D
> ```
>
> Depois instale as dependências dentro dela (próxima seção; a distro importada roda como root, então use `apt-get` sem `sudo`) e passe `-Distro IAM-Gauss8D` ao `scripts/gauss8d-wsl.ps1`. A distro antiga pode ser removida depois com `wsl --unregister Ubuntu-24.04` (isso apaga o registro dela; os dados já estavam inacessíveis) ou deixada como está. Se você tem um backup/export da distro antiga, importe-o com `wsl --import`.

### Instalação do runner (WSL2)

No Windows 11, instale o `invram-run` em uma venv dentro do WSL2:

```bash
wsl -d IAM-Gauss8D   # ou a sua distro (ex.: Ubuntu-24.04)
sudo apt update && sudo apt install -y python3-venv python3-pip ca-certificates   # se root, omita sudo
python3 -m venv ~/.venvs/invram
~/.venvs/invram/bin/pip install -U invram-run==0.2.4 tiktoken xgrammar

# Zero-Engram (recomendado para 32 GB): ~12 GB de download, 0 MB de engram na RAM
~/.venvs/invram/bin/invram-run setup --yes --engram none --model-dir ~/qwen4-12gb-1m --no-launch

# Alternativa de maior qualidade (precisa de mais RAM): use --engram full no lugar de none
```

O comando `setup` baixa e verifica o checkpoint do Hugging Face. O `--no-launch` evita iniciar o servidor antes de você definir a janela e a penalidade; o `invram-run` é Linux-only, então os comandos acima rodam dentro do WSL2 (ou de um container Linux). **`tiktoken` e `xgrammar`** são necessários para o tokenizer do Qwen4; sem eles o runner falha ao carregar o modelo com `No module named 'tiktoken'`/`xgrammar`.

Se os checkpoints já foram baixados (por exemplo, em `H:\Gauss8D\zero-engram` e `H:\Gauss8D\full-engram`), não é preciso rodar `setup` de novo: basta apontar `--model` para a pasta. No WSL2, os caminhos são `/mnt/h/Gauss8D/zero-engram` e `/mnt/h/Gauss8D/full-engram`; o lançador aceita o caminho do Windows e faz a conversão.

### Iniciar o servidor

No Windows, use o lançador incluído no repositório (ele já passa `--presence-penalty 1.0`, a janela e os flags de anti-loop):

```powershell
powershell -ExecutionPolicy Bypass -File .\scripts\gauss8d-wsl.ps1 -Distro IAM-Gauss8D -ModelDir 'H:\Gauss8D\zero-engram' -Engram none -MaxSeqLen 786432
# Full-Engram (use 24 GB de RAM no WSL; veja .wslconfig abaixo):
powershell -ExecutionPolicy Bypass -File .\scripts\gauss8d-wsl.ps1 -Distro IAM-Gauss8D -ModelDir 'H:\Gauss8D\full-engram' -Engram full -MaxSeqLen 786432
# janela intermediária:
powershell -ExecutionPolicy Bypass -File .\scripts\gauss8d-wsl.ps1 -Distro IAM-Gauss8D -ModelDir 'H:\Gauss8D\zero-engram' -Engram none -MaxSeqLen 524288
# 1M:
powershell -ExecutionPolicy Bypass -File .\scripts\gauss8d-wsl.ps1 -Distro IAM-Gauss8D -ModelDir 'H:\Gauss8D\zero-engram' -Engram none -MaxSeqLen 1000000
```

Se a sua distro se chama `Ubuntu-24.04` (padrão do script), omita `-Distro`. O lançador converte caminhos `H:\...` para `/mnt/h/...`; o script `scripts/gauss8d-wsl.ps1` usa 128K como padrão de `-MaxSeqLen`, então passe `-MaxSeqLen 786432` (ou o valor desejado) para 768K.

Dentro do WSL2, o comando equivalente é:

```bash
~/.venvs/invram/bin/invram-run serve \
  --model /mnt/h/Gauss8D/zero-engram --engram none \
  --host 127.0.0.1 --port 8088 \
  --max-seq-len 786432 --presence-penalty 1.0 \
  --loop-escape rollback --park ram --ram-budget auto
```

**Atenção ao `--max-seq-len`:** o padrão do `invram-run serve` é `8192`; o setup não altera isso. Para usar mais contexto, inicie o servidor com a janela desejada (128K = `131072`, 512K = `524288`, 768K = `786432`, 1M = `1000000`). O script e o IAM usam **128K** como padrão seguro; nesta máquina, **768K** carregou e respondeu nas duas edições com 24 GB de WSL (1M não foi testado). O IAM lê `/health`, usa a janela efetiva do runner e avisa se ela for menor que a configurada.

Verifique a saúde do endpoint com `curl http://127.0.0.1:8088/health`. Se o Windows não enxergar o `127.0.0.1:8088` do WSL2, use `-HostAddr 0.0.0.0` no lançador (e mantenha a porta restrita à rede local). Com Docker Desktop, use a imagem do repositório `invram-run`, publique a porta 8088 (`-p 8088:8088`), passe `--gpus all` e os mesmos flags de `serve`.

### Iniciar/parar o runner pelo IAM

Em **Ajustes › Gauss8D** há os botões **Iniciar runner**, **Parar runner** e **Reiniciar**, além de **Iniciar o runner ao abrir o IAM** (auto-start quando o servidor web do IAM sobe). Eles usam dois comandos configuráveis, executados no Windows:

```toml
[gauss8d]
engram = "none"                 # none = Zero-Engram; full = Full-Engram
auto_start = true
start_command = 'powershell.exe -NoProfile -ExecutionPolicy Bypass -File "H:\Gauss8D\iniciar-gauss8d.ps1" -Engram {engram} -MaxSeqLen {max_seq_len}'
stop_command = 'powershell.exe -NoProfile -ExecutionPolicy Bypass -File "H:\Gauss8D\parar-gauss8d.ps1"'
```

Os placeholders `{max_seq_len}` e `{engram}` são substituídos pelos valores de **Janela do Gauss8D** e **Edição do engram** no momento de iniciar. Por isso o perfil de contexto é simples: para **500K**, use `context_length = 500000`; para **768K**, use `786432` e clique em **Reiniciar** (ou rode o lançador com `-MaxSeqLen 786432`). **Salve** as alterações antes de iniciar/reiniciar. O auto-start só vale para o servidor web do IAM (`iam serve`/abrir o IAM), não para `iam run` no terminal.

Se o **Cloudroom** for o seu modelo principal, deixe `auto_start = false` (ou pare o runner antes de usá-lo): em 128K o Cloudroom ocupa quase toda a RTX e o runner precisa estar **parado**. O park libera VRAM, mas deixa ~1,9 GB em uso, o que não cabe junto com o Cloudroom em 64K/128K.

O lançador `scripts/gauss8d-wsl.ps1` inicia o runner com `--presence-penalty 1.0`, `--loop-escape rollback` e `--park ram --park-idle-seconds 300`: após **5 minutos ociosos** a GPU é liberada (park em RAM) e a próxima requisição acorda o modelo. O botão **Colocar em park** faz isso na hora. Sem auto-start, o runner continua sendo um processo externo que você pode iniciar manualmente pelo lançador; **desligar o toggle "Usar Gauss8D" não encerra o runner**.

### Ativar no IAM

1. Inicie o `invram-run` pelo botão **Iniciar runner** em Ajustes › Gauss8D, pelo lançador ou deixe o **auto-start** subir ao abrir o IAM.
2. Em **Ajustes › Gauss8D**, ligue **Usar Gauss8D** e confira URL, ID do modelo, janela, edição e penalidade; clique em **Verificar conexão** para ver modelo, `max_seq_len`, `presence_penalty`, edição do engram, loop-escape e se a GPU está em park.
3. Em **Modelos**, o modelo aparece com o ID anunciado pelo runner (no `invram-run 0.2.4`, normalmente `gauss8d::zero-engram` ou `gauss8d::full-engram`); selecione-o no chat (ou defina como modelo padrão). O atalho **Uncensored 1M** escolhe automaticamente o modelo `gauss8d::` que estiver online.

O mesmo ajuste pode ser feito em `~/.iam/config.toml`:

```toml
[gauss8d]
enabled = true
base_url = "http://127.0.0.1:8088/v1"
api_key = "invram-local"
model = "zero-engram"      # ID anunciado pelo runner em /v1/models
context_length = 500000    # janela/perfil atual; precisa bater com o --max-seq-len
presence_penalty = 1.0
engram = "none"            # zero-engram; use "full" para Full-Engram
auto_start = true          # inicia o runner ao abrir o servidor web do IAM
start_command = 'powershell.exe -NoProfile -ExecutionPolicy Bypass -File "H:\Gauss8D\iniciar-gauss8d.ps1" -Engram {engram} -MaxSeqLen {max_seq_len}'
stop_command = 'powershell.exe -NoProfile -ExecutionPolicy Bypass -File "H:\Gauss8D\parar-gauss8d.ps1"'
```

**Ligar/desligar:** desligar o toggle tira o provider do roteador do IAM e esconde o modelo; o servidor `invram-run` continua rodando (como o LM Studio/Ollama). Para liberar VRAM quando o modelo estiver ocioso, use `--park ram` (o lançador já usa), o botão **Colocar em park** em Ajustes › Gauss8D ou `POST http://127.0.0.1:8088/v1/invram/park`.

### Chamadas de ferramentas no Gauss8D

Com o perfil de ferramentas **full** (~33 esquemas), o Qwen4 base rodando no `invram-run 0.2.4` costuma **descrever o plano no raciocínio e encerrar sem emitir a chamada** (`finish=stop`, `tool_calls=[]`). Não é o IAM que descarta a ação: o modelo não chegou a pedir a ferramenta. Por isso o IAM usa **`tool_profile = "core"` por padrão para o provider `gauss8d`** (e o perfil core inclui `create_xlsx` e `preview_document`, além de `list_dir`, `read_file`, `write_file`, `bash`, `skill`, `glob`, `grep` etc.). Com core, chamadas simples como `list_dir`, `glob` e `bash` funcionam e o agente continua o laço; foi assim que ele passou a listar arquivos e encadear ferramentas nesta máquina.

Ainda há limite: ferramentas de escritório com esquema grande, como `create_xlsx`, continuam falhando de forma intermitente no Gauss8D 0.2.4 — o modelo planeja a chamada e para, e o IAM mostra o aviso "A ferramenta create_xlsx não foi usada". Para tarefas agenticas de planilha/Word/PPT, prefira o **Cloudroom** (Modo Uncensored) ou outro modelo com tool calling estável; o Gauss8D segue ótimo para leitura/contexto longo, análise e respostas em JSON (como no CurriculX). Desligar o raciocínio (`enable_thinking=false`) piora: no 0.2.4 o Qwen4 com ferramentas gera saída sem sentido. O formato `tool_format = "xml"` também não resolveu; mantenha `native`.

Se quiser testar o perfil completo mesmo assim, use um preset; para voltar ao recomendado, remova-o:

```toml
[[model_presets]]
match = "*zero-engram*"
tool_profile = "full"
```

### Penalidade de presença e loops

- O IAM envia `presence_penalty = 1.0` por requisição para o Gauss8D (inclusive na compactação de contexto), reduzindo repetições e loops.
- O lançador também inicia o runner com `--presence-penalty 1.0` e `--loop-escape rollback`, que interrompe loops de raciocínio dentro de `<think>`.
- Um preset de modelo com `presence_penalty` explícito (via Ajustes do modelo ou `/context`) tem prioridade sobre o padrão do Gauss8D.
- O IAM mantém ainda sua própria detecção de chamadas de ferramenta repetidas; as três camadas são complementares.

### Zero-Engram × Full-Engram

As duas edições são o **mesmo Qwen4-35B-A3B Gauss8D** e usam a mesma GPU de ~12 GB. A diferença é uma tabela extra de conhecimento (*engram*) que fica na **RAM da CPU**:

| | Zero-Engram (`--engram none`) | Full-Engram (`--engram full`) |
|---|---|---|
| Engram na CPU | 0 MB (`tablefree`) | ~10,56 GB de RAM |
| VRAM da GPU | ~12 GB | ~12 GB |
| AgentSmoke-50 (model card) | 45/50 | 50/50 |
| GPQA-Diamond (model card) | 50,5% | 58,1% |
| Melhor para | 500–768K em 32 GB; alternar com o Cloudroom; mais RAM livre | Mais conhecimento factual/raciocínio quando há RAM sobrando |

Na prática, **comece pela Zero-Engram** (é a recomendada para 32 GB e para 500–768K); use a **Full-Engram** se quiser a melhor qualidade factual e tiver ~24 GB de RAM disponíveis (por exemplo, `memory=24GB` no `.wslconfig`). O IAM mostra a edição ativa no status (`Zero-Engram (sem engram na RAM)` ou `Full-Engram (engram na CPU)`), e **Ajustes › Gauss8D › Edição do engram** escolhe qual o comando de início usa. *Park* libera a VRAM, mas não a RAM: com a Full em park, pesos e engram continuam na RAM.

### Contexto e memória na prática

- O modelo oferece **até 1M tokens** de contexto; o **IAM usa 128K por padrão** para o Gauss8D (independente da janela global dos outros modelos) e aceita ajuste até 1M em Ajustes › Gauss8D. Nesta máquina, **500K** (`500000`, Zero), **512K** (`524288`) e **768K** (`786432`, Zero e Full) foram testados; **1M** não foi testado e fica no limite dos 12 GB (a model card cita até 1M). O perfil atual é **500K**, escolhido para deixar mais VRAM de folga.
- Em GPUs de 12 GB, o espaço livre importa mais que o total: o boot usa ~10,76 GiB e, em ~1M, o consumo chega a ~11,98 GB. No Windows, o desktop/Shell/Steam já podem ocupar 1–2 GB da RTX; feche apps de GPU ou use a iGPU para o vídeo antes de iniciar o runner, senão o carregamento pode falhar por falta de VRAM.
- O `invram-run` informa queda de desempenho em contextos muito longos: em uma RTX 3060 12 GB, o preenchimento de ~1M tokens levou cerca de 31 minutos, com pico de ~14,5 GiB de RAM na edição Zero-Engram. Uma RTX 2060 é mais lenta; no dia a dia use 128K–256K e, para tarefas longas, 512K–768K; reserve 1M para quando valer a pena esperar.
- A edição **Full-Engram** melhora qualidade (AgentSmoke-50 50/50 e GPQA-Diamond 58,1%, contra 45/50 e 50,5% da Zero-Engram, segundo a model card), mas soma 10,56 GB de RAM de CPU. Em um PC com 32 GB e WSL, monitore a memória; se o WSL estiver limitado a 16 GB, comece pela Zero-Engram.
- Para testar a Full-Engram em 32 GB, considere liberar ~24 GB para o WSL em `%USERPROFILE%\.wslconfig` (`[wsl2]` / `memory=24GB`), deixando o restante para o Windows; a Zero-Engram em 1M também fica mais confortável com essa margem.
- A opção **Liberar VRAM ao alternar** do Modo Uncensored usa *park*: libera a VRAM, mas mantém os pesos do Gauss8D na RAM. Com Full-Engram isso pode ocupar ~20 GB de RAM; para alternar com o Cloudroom em 32 GB, prefira a Zero-Engram ou pare o runner antes de carregar o Cloudroom.
- A janela do runner e a do IAM precisam estar alinhadas. O IAM mostra a diferença no status e limita o contexto à janela efetiva do runner; ainda assim, reinicie o runner com `--max-seq-len` maior se quiser aproveitar mais contexto.

### Licenças

Os pesos do Qwen4-35B-A3B Gauss8D são Apache-2.0. O `invram-run` tem licença própria (binário local gratuito para uso pessoal, pesquisa e interno single-GPU, com patente pendente); ele não é MIT e não é distribuído junto com o IAM. Leia a licença do runner antes de usar comercialmente ou redistribuir.

## Modo Uncensored

O **Modo Uncensored** é um atalho de modelo + pré-prompt para quem alterna entre dois usos: um chat uncensored em GGUF (por exemplo, o Qwen4 Cloudroom 2-bit no llama.cpp) e tarefas de agente com contexto longo no Gauss8D. Ele não muda o modo de permissão nem relaxa as regras de aprovação de ferramentas: troca o modelo, o pré-prompt e, opcionalmente, libera a VRAM entre os dois.

Configure em **Ajustes › Modo Uncensored**:

- **Ativar Modo Uncensored** — mostra o seletor na barra do chat.
- **Modelo do atalho Uncensored** — normalmente o seu GGUF uncensored (ex.: `gguf:davidondrej/Qwen4-35B-A3B-Cloudroom-GGUF/Qwen4-35B-A3B-Cloudroom-2bit`).
- **Modelo do atalho Uncensored 1M** — o Gauss8D (ex.: `gauss8d::zero-engram`); o atalho usa o modelo `gauss8d::` que estiver online, então funciona também quando você troca para `full-engram`.
- **Pré-prompt do modo** — por padrão `uncensored`.
- **Liberar VRAM ao alternar** — recomendado em GPUs de 12 GB: ao entrar em `Uncensored 1M`, descarrega o GGUF configurado como chat; ao voltar para `Uncensored` (ou `Normal` saindo do 1M), pede ao runner para colocar o Gauss8D em park. O runner acorda na próxima requisição.

Na barra do chat aparecem três opções: **Normal**, **Uncensored** e **Uncensored 1M**. `Uncensored` aplica o modelo de chat + o pré-prompt; `Uncensored 1M` aplica o Gauss8D + o mesmo pré-prompt; `Normal` restaura o modelo e o pré-prompt que você usava antes. Também dá para trocar o modelo manualmente depois; o seletor apenas indica quando o par configurado está ativo.

Equivalente em `~/.iam/config.toml`:

```toml
[uncensored]
enabled = true
prompt = "uncensored"
chat_model = "gguf:davidondrej/Qwen4-35B-A3B-Cloudroom-GGUF/Qwen4-35B-A3B-Cloudroom-2bit"
agent_model = "gauss8d::zero-engram"
free_vram_on_switch = true
```

O pré-prompt padrão fica em [assets/defaults/prompts/uncensored.md](assets/defaults/prompts/uncensored.md) e é instalado em `~/.iam/prompts/uncensored.md`. Ele pede respostas diretas, sem sermões, moralização ou disclaimers não solicitados, mantendo as regras de uso de ferramentas (ler antes de editar, confirmar ações destrutivas, não inventar resultados). Edite o arquivo para ajustar o tom. No terminal, os mesmos efeitos podem ser obtidos com `/model <spec>` e `/prompt uncensored`.

**Contexto do Cloudroom:** o preset `*cloudroom*` define a janela do GGUF no llama.cpp. Nesta máquina ele estava em 32K e foi testado em **64K** e **128K**: ambos carregaram (`n_ctx_slot=65536` e `131072`) e responderam corretamente a uma agulha no meio de um texto longo — **44.667 tokens em 64K** (~104 s) e **69.866 tokens em 128K** (~186 s), com ~18–21 tokens/s de geração. O 128K usou ~10,8 GB de VRAM e deixou ~5,5 GB de RAM livre; o 64K usou ~11,2 GB de VRAM. O IAM soma ~13,7K tokens de sistema/ferramentas, então o espaço útil de conversa fica em torno de **50K no perfil 64K** e **117K no 128K**. Os 500K do Gauss8D não valem para o Cloudroom: 500K de cache KV não cabe na RTX 2060 + 24 GB do WSL. Para carregar o Cloudroom em 128K, o runner do Gauss8D precisa estar **parado**; por isso esta instalação está com `gauss8d.auto_start = false`. Para voltar ao Gauss8D, descarregue o Cloudroom em **Modelos › Descarregar**, inicie o runner em **Ajustes › Gauss8D** (500K) e selecione `zero-engram`.

Para o atalho `Uncensored`, o Cloudroom GGUF é carregado pelo fluxo normal do llama.cpp (o IAM gerencia o `llama-server`); o atalho `Uncensored 1M` só funciona quando o `invram-run` estiver rodando e o provider Gauss8D estiver ligado. O atalho não inicia nem encerra nenhum dos dois servidores. Sem a opção de liberar VRAM, os dois modelos podem ficar carregados ao mesmo tempo — em 12 GB isso não cabe; nesse caso, descarregue o Cloudroom em **Modelos › Descarregar** e use **Ajustes › Gauss8D › Colocar em park** antes de alternar. Em **64K/128K**, o park não basta: pare o runner do Gauss8D.

## Usar o Gauss8D em outros apps (API OpenAI)

O `invram-run` expõe uma API OpenAI-compatível em `http://127.0.0.1:8088/v1` (`/chat/completions` e `/models`). Qualquer app que aceite um provedor "OpenAI-compatível" pode usar o mesmo Qwen4/Gauss8D **sem passar pelo agente do IAM** — basta o runner estar rodando (o IAM não precisa estar aberto). Use:

- **Base URL:** `http://127.0.0.1:8088/v1`
- **API key:** qualquer valor não vazio, ex.: `invram-local` (o runner local aceita)
- **Model:** o ID real da edição que estiver rodando, ex.: `zero-engram` (ou `full-engram`)
- **presence_penalty:** o lançador já inicia com `1.0` como padrão; a requisição pode omitir ou mandar o próprio valor

Exemplo com o **CurriculX** (que já tem um conector "DeepSeek (API)" compatível com OpenAI): em **Conectores › DeepSeek (API)**, preencha **Base URL** `http://127.0.0.1:8088/v1`, **API Key** `invram-local`, **Modelo** `zero-engram`, salve, clique em **Testar** e depois em **Usar DeepSeek**. O texto (análise de vaga, carta, triagem) passa a usar o Gauss8D; a visão continua no Claude, se configurada. Testei uma requisição no formato do CurriculX (JSON mode, `max_tokens=1800`): resposta JSON válida em ~17 s com a Zero-Engram em 500K. O timeout de IA do CurriculX é 60 s; para tarefas muito longas, aumente `AI_TIMEOUT_MS` em `server/index.mjs` ou mantenha o runner acordado.

Isso não altera a automação do LinkedIn nem as políticas do CurriculX: o modelo só prepara/análisa; o envio continua sendo uma ação sua (e automação de envio em massa deve respeitar os termos do LinkedIn).

## Interface web

```bash
iam serve --open
```

A interface fica em `http://127.0.0.1:7421` (ou no endereço definido com `--addr`). Ela abre na hora; os servidores MCP se conectam em segundo plano.

<p align="center">
  <img src="docs/screenshots/olho.gif" alt="Cena inicial do IAM com o olho em braille que pisca" width="380">
</p>

- **Chat:** seletor de modelo com status (carregado, carregando com %, erro), pré-prompt, modo de permissão, ferramentas em cartões com tempo de execução, raciocínio recolhível, código com destaque e botão de copiar, menu `/` com comandos e skills, anexos, colar e arrastar imagens, medidor de contexto e tokens/s.
- **Atividade do agente:** cada resposta tem um painel recolhível com o que está acontecendo **em qualquer prompt** — fase atual (lendo o prompt do passo, pensando, escrevendo, executando ferramenta…), tempo, número de chamadas ao modelo e de ferramentas. Clique no resumo para expandir e ver cada chamada ao modelo (prompt, cache, tokens gerados, tok/s e ocupação do contexto) e cada ferramenta; o painel lembra a repetição de chamadas idênticas, de arquivo reescrito/editado e de comando repetido e abre sozinho com um aviso de possível laço. O texto **"prompt do passo"** é o processamento da chamada atual — não é o limite de contexto; o contexto acumulado fica no medidor de contexto.
- **Editar e reenviar:** cada mensagem do usuário tem um lápis; ele carrega o texto no compositor para você corrigir/acrescentar dados (e anexar novos arquivos). Ao reenviar, o IAM **descarta a mensagem original e todas as respostas seguintes** e roda o novo texto como se fosse aquele turno; a edição cancela com **Cancelar**. É útil para trocar uma senha, corrigir um caminho ou complementar um pedido sem começar outra conversa.
- **Parar:** botão de parar (ou `Esc`) interrompe a resposta na hora, inclusive no meio de uma ferramenta.
- **Modelos:** RAM/VRAM, GGUFs do PC com estimativa de memória, carregamento com progresso e etapa atual, modelos carregados, provedores, busca e download no Hugging Face e papéis (visão, rápido, subagentes).
- **Notebooks:** criar notebooks, arrastar arquivos e pastas, colar texto, ligar/desligar fontes, testar a busca e gerar guia.
- **Biblioteca:** skills, agentes, comandos, pré-prompts e plugins carregados.
- **Conectores:** servidores MCP instalados e catálogo com login OAuth; erros vêm com explicação do que fazer.
- **Ajustes:** tema, cor de destaque, fonte, idioma (pt-BR, en, es), exibição, pré-prompt, permissões, papéis, temperatura, contexto e pastas de trabalho.
- **Cenas e mascotes ASCII:** a tela inicial tem o olho em braille que pisca e a baleia que solta jatos; o mascote do chat pode ser gato, baleia, raposa ou robô e reage ao que o IAM está fazendo. A cena escolhida fica no navegador.
- **Prévia de documentos:** PPTX, DOCX, XLSX e PDF gerados abrem num painel lateral com miniaturas, navegação por teclado, visualização ampliada e botão de baixar. A prévia usa o LibreOffice.

O tema e a cor de destaque são configuráveis; a imagem acima mostra o tema escuro com destaque âmbar. A interface é feita para uso local: não há login nem autenticação de usuário.

### Comandos no chat do terminal

`/help`, `/model`, `/models`, `/mode`, `/prompt`, `/prompts`, `/system`, `/context`, `/ps`, `/load`, `/unload`, `/search`, `/download`, `/logs`, `/clear`, `/compact`, `/resume`, `/skills`, `/agents`, `/tools`, `/mcp`, `/plugins`, `/todos`, `/pasta`, `/pasta+`, `/pastas`, `/notebook`, `/vision`, `/<comando-personalizado>` e `/<skill>`. `Ctrl+C` interrompe a resposta atual.

## Agente, ferramentas e permissões

O agente trabalha com ferramentas reais. As principais estão agrupadas abaixo; a lista exata aparece em `/tools` ou no painel de ferramentas.

| Área | Ferramentas | O que fazem |
|---|---|---|
| Arquivos e busca | `read_file`, `write_file`, `edit_file`, `list_dir`, `make_dir`, `glob`, `grep`, `find_files`, `folders` | Leem, editam e criam arquivos (inclusive `.xlsx`/`.ods` na leitura), buscam por nome e conteúdo e gerenciam pastas de trabalho. |
| Terminal | `bash` | PowerShell no Windows, bash no Linux; processos em segundo plano. |
| Web e navegador | `web_search`, `web_fetch`, `browser`, `desktop` | Buscam e leem páginas, baixam conteúdo, controlam Chrome/Edge e, no Windows, capturam tela, mouse, teclado e janelas. |
| Documentos e dados | `create_xlsx`, `create_pptx`, `create_docx`, `create_pdf`, `create_diagram`, `preview_document`, `sql` | Geram planilhas, apresentações, documentos, PDFs e diagramas; renderizam prévias; consultam SQLite, MySQL/MariaDB e PostgreSQL. |
| Engenharia | `github`, `task`, `check_environment`, `install_dependency` | Repositórios, issues, PRs e arquivos no GitHub; subagentes; diagnóstico e instalação de dependências do sistema. |
| Modelos e visão | `models`, `vision` | Listam, baixam, carregam e descarregam modelos; analisam imagens com o modelo de visão. |
| Agente e memória | `skill`, `todo_write`, `ask_user`, `memory`, `chat_search` | Carregam skills, lista de tarefas, perguntas ao usuário, memória global/projeto e busca em conversas salvas. |
| MCP / conectores | `mcp__<servidor>__<ferramenta>` | Tudo o que os servidores MCP conectados expõem. |

### Laços de ferramentas e entregáveis

Modelos locais pequenos às vezes repetem a mesma chamada em vez de concluir. O IAM não fica só avisando:

- **Chamada idêntica repetida:** quando a mesma ferramenta é chamada com os mesmos argumentos e devolve o mesmo resultado pela 2ª vez, o IAM **desativa aquela ferramenta só pelo resto daquela execução** e injeta uma diretriz no prompt para mudar de abordagem ou entregar o arquivo. O painel de atividade mostra o aviso e a desativação. Se, mesmo assim, a mesma assinatura se repetir 3×, o IAM interrompe com uma mensagem clara.
- **Entrega pendente após exploração longa:** em pedidos de planilha/apresentação/documento, depois de **30 passos de ferramenta** sem o arquivo criado, o IAM desativa as ferramentas de exploração (ler, listar, buscar, executar, escrever arquivos comuns) e deixa disponíveis as de entrega (`create_xlsx`, `create_docx`, `create_pptx`, `create_pdf`, `create_diagram`, `preview_document`, `skill`, `ask_user`). Se o arquivo ainda não sair em **6 tentativas**, aborta com uma mensagem em vez de continuar por muitos minutos.
- **Validação do `create_xlsx`:** o gerador não entrega mais um arquivo parcial. Se uma aba pedida (dados, resumo ou premissas) falhar, se uma aba de dados ficar sem linhas/colunas, se um resumo não tiver `from`/`by`/`values` válidos ou se o painel/gráfico/KPI apontar para uma aba ou coluna inexistente, o arquivo **não é salvo** e o erro volta para o modelo corrigir. O `create_xlsx` também recusa um painel que dependa de abas de dados que não estejam no mesmo spec. Assim, um painel bonito com gráficos vazios não é mais aceito como entrega.
- **Como acompanhar:** os avisos `[IAM] ...` aparecem no painel de atividade e no histórico; o resumo mostra "⚠ possível repetição", as chamadas e as ferramentas. A interrupção pode ser feita a qualquer momento com **Parar/Esc**.
- Os limites valem apenas para a execução atual; na próxima mensagem as ferramentas voltam ao normal. Tarefas sem documento prometido continuam usando o limite normal de turnos (`max_turns`) e a detecção de repetição.

### Navegador: o próprio do IAM ou o seu

- **Próprio** (`browser.mode = "proprio"`, padrão): o IAM abre o Chrome/Edge com o perfil `~/.iam/browser-profile`. Os logins feitos nele ficam salvos.
- **Seu** (`"usuario"`): usa o Chrome/Edge que já está aberto, com seus logins. Uma vez só, abra `chrome://inspect/#remote-debugging` (Chrome 144+; no Edge, `edge://inspect/#remote-debugging`) e ative a depuração remota; na primeira conexão, permita o acesso. O IAM trabalha numa aba nova.
- **Auto** (`"auto"`): usa o seu quando disponível e o próprio nos demais casos.
- **Headless:** `browser.headless = true` abre o navegador próprio com `--headless=new`, mantendo o perfil e os logins.

O modo padrão fica em **Ajustes › Agente**. O agente também pode escolher por chamada (`browser{mode:"usuario"}`) e ver a situação com `browser{action:"status"}`.

### Web: buscar, ler e baixar

- `web_search` descobre resultados (DuckDuckGo sem chave; SearXNG ou Brave podem ser configurados); `web_fetch` lê uma URL (HTML→texto, JSON ou texto).
- Use `web_search`/`web_fetch` quando a resposta depender de dados externos ou atuais, o usuário pedir, houver URL/fato a conferir ou você não tiver certeza; cite as URLs e não invente o que não leu.
- Prefira `github` para repositórios/issues/arquivos, `models` ou a API do Hugging Face para modelos e `curl -L` no `bash` para baixar arquivos.
- Use `browser` próprio (de preferência headless) quando a página exigir JavaScript, sessão ou bloquear clientes HTTP simples. Login, CAPTCHA e paywall ficam com o usuário.

### Permissões e modo autônomo

Antes de agir, o IAM classifica cada chamada — o modelo não decide. As categorias incluem **leitura**, **editar arquivo**, **rodar comando**, **criar arquivo**, **baixar/instalar**, **enviar/publicar**, **remover** e **mexer no sistema**. Comandos de shell são analisados por partes (`;`, `&&`, `|`), e vale a parte mais arriscada. Ferramentas MCP são classificadas pelo nome (por exemplo, `send_email` é envio e `delete_item` é remoção).

| Modo | Faz sozinho | Pergunta |
|---|---|---|
| `ask` — Perguntar | leitura | todo o resto |
| `auto-edit` — Editar | leitura, editar e criar dentro da pasta | o resto |
| `autonomo` — Autônomo | o que estiver como `allow` | o que estiver como `ask` |
| `plan` — Plano | leitura | bloqueia o resto |
| `yolo` — Livre | tudo | só sistema, se `yolo_asks_system = true` |

Se ninguém responder em `wait_s` segundos (padrão 300), a ação é **negada** e o agente segue com o que der, listando no fim o que ficou pendente. O cartão de autorização oferece **Sempre nesta conversa**, **Só perguntar para criar, remover e baixar** e **Não perguntar mais neste chat**.

```toml
permission_mode = "autonomo"

[permissions]
wait_s = 300                 # 0 = espera sempre
yolo_asks_system = true
allow = ["bash:git status*", "bash:cargo test*", "write:src/**", "mcp__notion__*"]
deny  = ["bash:rm -rf /*", "bash:git push*"]

[permissions.autonomo]       # allow | ask | deny
edit = "allow"
exec = "allow"
create = "ask"
download = "ask"
send = "ask"
delete = "ask"
system = "ask"
outside = "ask"              # editar/criar fora da pasta de trabalho
```

**Limite importante:** um script executado como comando (`python gerar.py`) pode criar ou apagar arquivos internamente, e o IAM não vê isso antes de rodar. Para controle total, use `exec = "ask"` ou o modo `plan` para leitura.

### Pastas de trabalho

Cada conversa tem uma **pasta principal** (onde rodam comandos e caminhos relativos) e pode ter pastas extras liberadas. Use o botão de pasta no chat, `/pasta caminho` (troca a principal), `/pasta+ caminho` (adiciona) e `/pastas` (lista), ou peça no prompt. O agente usa a ferramenta `folders` e você aprova no cartão; “Sempre” transforma a pasta em confiável.

Em **Ajustes › Pastas de trabalho** ficam as pastas confiáveis (liberadas em todas as conversas), a pasta principal das novas conversas e a opção de restringir também a leitura às pastas liberadas. Fica em `[workspace]` no `config.toml`.

## Documentos, planilhas e diagramas

Para apresentações, Word, planilhas e PDFs, o agente segue o mesmo processo: carrega a skill do formato (`apresentacoes-design`, `documentos-word`, `planilhas-design`, `pdf-design`), planeja o roteiro, gera com a ferramenta pronta (sem escrever scripts), corrige avisos de layout e roda `preview_document` para revisão visual.

- **`create_xlsx`** — planilhas profissionais por abas: painéis com KPIs em fórmula, tendências, rankings, roscas, funis e tabelas com variação; resumos por `SUMIFS`/`COUNTIFS` que recalculam; base em tabela do Excel; premissas com nomes; aba Sobre. O painel tem quatro temas (`claro`, `escuro`, `grafite`, `navy`) e visões numa grade de 12. Bases longas vêm de CSV/JSON/XLSX (`rows_from`). Usa Python + openpyxl; sem ele, cai no modo simples embutido.
- **`create_pptx`** — apresentações no padrão executivo/analítico: tag acima do título, título-conclusão, KPIs com variação, caixas “O QUE ISSO DIZ”, tabelas, agenda, cartões de plano, seções escuras, capa dividida, gráficos nativos, ícones Lucide e rodapé. Confere se os textos cabem e devolve avisos de layout.
- **`create_docx`** — documentos Word com capa em página própria, títulos numerados, KPIs, caixas de leitura, tabelas, citações e rodapé com página.
- **`create_pdf`** — Markdown/HTML → PDF com capa, KPIs, tabelas, callouts, gráficos SVG e paginação.
- **`create_diagram`** — ER, fluxogramas, arquitetura e grafos, com ou sem cor, em `.svg`, `.png`, `.pdf`, `.html` ou `.mmd`.
- **`preview_document`** — converte PPTX/DOCX/XLSX/PDF em imagens com LibreOffice, abre a prévia no painel lateral e pode pedir ao modelo de visão uma revisão por página; em planilhas, acusa erros de fórmula.
- **`sql`** — SQLite, MySQL/MariaDB e PostgreSQL: consultas e leitura de esquema com diagrama ER.

<p align="center">
  <img src="docs/screenshots/planilhas-quatro-temas.png" alt="Exemplo de painel de vendas gerado pelo create_xlsx nos quatro temas" width="700">
</p>

<p align="center"><sub>Exemplo de painel gerado pelo <code>create_xlsx</code> nos quatro temas (dados fictícios).</sub></p>

Paletas compartilhadas por planilhas, PDFs e diagramas: `oceano`, `esmeralda`, `grafite`, `corporativo`, `terra`, `violeta`, `mono` e outras disponíveis nas ferramentas. Os ícones dos slides são da biblioteca [Lucide](https://lucide.dev) (licença ISC), já convertidos e embutidos no IAM.

`write_file` ajusta a codificação pelo tipo de arquivo: `.bat`/`.cmd` com CRLF (e `chcp 65001` quando há acentos), `.ps1` e `.csv` com BOM UTF-8 quando há acentos. A skill `scripts-windows` traz as regras de scripts; a `dependencias`, o que fazer quando falta algo instalado.

## Skills, agentes, comandos e plugins

O IAM segue o formato do Claude Code e lê recursos de `~/.iam`, `~/.claude`, `./.claude` e `./.iam`:

- `skills/<nome>/SKILL.md` — skills. Já vêm com o IAM: `apresentacoes-design`, `criar-projeto`, `dependencias`, `diagramas`, `documentos-word`, `github-fluxo`, `javascript-node`, `modelos-locais`, `navegador`, `no-ai-slop`, `pdf-design`, `pesquisa-web`, `planilhas-design`, `python`, `react`, `react-native`, `rust`, `scripts-windows`, `sql-bancos` e `visao`.
- `agents/<nome>.md` — subagentes (frontmatter `name`, `description`, `tools`, `model`). Por padrão: `explorador`, `planejador`, `programador`, `pesquisador` e `revisor`; o plugin de exemplo traz o `depurador`.
- `commands/<nome>.md` — viram `/nome args` (`$ARGUMENTS`, `$1`…). Exemplos: `commit`, `plano`, `revisar`, `testar`.
- `prompts/<nome>.md` — pré-prompts (`padrao`, `programador`, `pesquisador`, `conciso`, `tutor`, `assistente`, `uncensored`). Use `-p nome`, `/prompt nome` ou `iam prompts use nome`.
- `plugins/**/.claude-plugin/plugin.json` (ou `.iam-plugin`) — pacotes com skills, agentes, comandos e MCP.
- `mcp.json`/`.mcp.json` — servidores MCP (veja [Conectores MCP](#conectores-mcp)).
- `IAM.md`, `CLAUDE.md` ou `AGENTS.md` no projeto — instruções do projeto, carregadas automaticamente.

### Instalando recursos de terceiros

```bash
iam skills install usuario/repo                # baixa de um repositório GitHub, URL git ou pasta local
iam plugins install usuario/repo               # marketplace no formato Claude (todos os plugins)
iam plugins install plugin@usuario/repo        # só um plugin do marketplace
```

O instalador de skills procura arquivos `SKILL.md` no repositório. Prefira revisar o conteúdo antes de instalar: skills podem incluir instruções e scripts que serão executados com as suas permissões.

### Criando uma skill

```markdown
---
name: revisar-sql
description: Use quando o usuário pedir revisão de consultas SQL ou otimização de índice.
---

# Revisar SQL

1. Leia o esquema e as consultas envolvidas.
2. Explique o plano de execução e aponte índices, junções e filtros problemáticos.
3. Sugira a versão corrigida e um teste para validar.
```

Salve em `~/.iam/skills/revisar-sql/SKILL.md` (ou no projeto, em `.iam/skills/`). O nome e a descrição vêm do frontmatter; a descrição é usada para o modelo decidir quando carregar a skill.

### Comandos personalizados e prompts

Um comando é um Markdown em `~/.iam/commands/`. Por exemplo, `revisar.md` vira `/revisar`. Use `$ARGUMENTS` para o texto completo ou `$1`, `$2` para argumentos posicionais. Os pré-prompts permitem trocar o tom/roteiro do agente sem reiniciar o IAM.

> **Hooks do Claude Code** (`PreToolUse`, `PostToolUse` etc.) ainda não são executados. Plugins carregam skills, agentes, comandos e MCP; consulte [Limitações conhecidas](#limitações-conhecidas).

## Conectores MCP

O IAM fala MCP por **stdio**, **HTTP** e **SSE**, e conecta os servidores em segundo plano. As ferramentas aparecem no agente como `mcp__<servidor>__<ferramenta>` e são classificadas pelas permissões pelo nome.

```bash
iam mcp add fs -- npx -y @modelcontextprotocol/server-filesystem "$HOME/projetos"
iam mcp add fetch -- uvx mcp-server-fetch
iam mcp enable playwright
iam mcp test <servidor>       # conecta e lista as ferramentas
iam mcp list
iam connectors                # catálogo de conectores remotos
iam connectors add notion     # adiciona e abre o login OAuth no navegador
```

No Windows, troque `"$HOME/projetos"` por `"$env:USERPROFILE\projetos"` (PowerShell) ou pelo caminho desejado. Servidores também podem vir de `mcp.json`, `.mcp.json`, `~/.claude.json` e de plugins. Os principais conectores remotos disponíveis no catálogo incluem Notion, Linear, Atlassian (Jira/Confluence), Asana, GitHub, Sentry, Stripe, Intercom, Canva, monday.com, Attio, Hugging Face, Jam, Context7 e Cloudflare Docs; qualquer URL MCP compatível também funciona.

O login OAuth 2.1 faz descoberta de metadados, registro dinâmico de cliente e PKCE, e renova o token sozinho. Na web, cada servidor tem **Entrar**, **Reconectar** e **Ativar/Desativar**, com erros explicando o que fazer (programa faltando, variável não definida na URL, endereço errado ou login).

> Ferramentas MCP podem ler dados, enviar mensagens, alterar sistemas e executar comandos dependendo do servidor. Instale e conceda acesso apenas a servidores em que você confia.

## Notebooks (RAG) e memória

### Notebooks

Os notebooks permitem conversar com vários documentos sem estourar o contexto. Os arquivos ficam indexados em `~/.iam/notebooks`; a cada pergunta, só os trechos mais relevantes (até `notebook_tokens`, padrão 6000, e no máximo 40% do espaço livre) vão para o modelo, com citações `[1]`, `[2]`. O modelo pode buscar mais com `notebook_search` e ler uma fonte por partes com `notebook_read`.

- **Formatos:** PDF (com `pdftotext` do poppler, se instalado, senão o leitor embutido), DOCX, PPTX, XLSX/ODS/CSV, HTML, TXT/MD, JSON, código, Jupyter e imagens (descritas pelo modelo de visão).
- **OCR:** PDFs escaneados, ou páginas escaneadas dentro de PDFs comuns, passam por OCR automaticamente apenas nas páginas sem texto. O PDFium (`iam ocr install`) renderiza a página; o Tesseract (`winget install UB-Mannheim.TesseractOCR`) ou o modelo de visão lê o texto. `iam ocr` mostra o que está disponível. Config: `[ocr] engine = "auto" | "tesseract" | "vision" | "off"`, `languages = "por+eng"` e `dpi = 300`.
- **Busca:** BM25 (palavras-chave, sem modelo) sempre; com um modelo em `roles.embedding` (por exemplo `ollama::bge-m3`, `gguf:nomic-embed-text-v1.5` ou `lmstudio::text-embedding-nomic-embed-text-v1.5`), busca também por significado e combina as duas.
- **Web:** aba **Notebooks** (criar, arrastar arquivos/pastas, colar texto, ligar/desligar fontes, testar a busca, gerar guia). No chat, o clipe aceita documentos (viram o notebook da conversa) e o botão de livro anexa notebooks.
- **Terminal:** `iam nb add "Contratos" pasta/ arquivo.pdf`, `iam nb show contratos`, `iam nb search contratos multa`, `iam -n contratos` (chat com o notebook), `/notebook nome` dentro do chat.

Para ativar a busca semântica, defina `roles.embedding` em `~/.iam/config.toml` (ou nos papéis em Ajustes):

```toml
[roles]
embedding = "ollama::bge-m3"
```

Sem um modelo de embedding, os notebooks continuam funcionando com busca por palavra-chave.

### Memória

- `~/.iam/memory.md` — memória global, injetada no prompt de sistema (até 6.000 caracteres).
- `<pasta>/.iam/memory.md` — memória do projeto.
- O agente pode acrescentar, listar, remover ou substituir entradas com a ferramenta `memory` (`action=add|list|remove|replace`, `scope=global|projeto`). Na web, a memória global pode ser editada em **Ajustes › Memória**.
- Diferente do Claude, o IAM **não faz extração/consolidação automática em segundo plano**: a gravação é feita pelo agente quando você pede para lembrar, ou por você editando o arquivo.
- `chat_search` procura por palavra-chave nas conversas salvas quando você pede para lembrar de outro chat.

Instruções de projeto (`IAM.md`, `CLAUDE.md`, `AGENTS.md`) são carregadas automaticamente e complementam a memória; use-as para regras permanentes do repositório.

## Configuração e pastas

O diretório global é `~/.iam` (no Windows, `%USERPROFILE%\.iam`). A variável `IAM_HOME` pode apontar para outro diretório, útil para testes isolados.

| Caminho | Conteúdo |
|---|---|
| `config.toml` | Configuração principal (modelos, papéis, permissões, aparência, logs, pastas). |
| `skills/`, `agents/`, `commands/`, `prompts/`, `plugins/` | Recursos carregados pelo agente. |
| `mcp.json` | Servidores MCP adicionais. |
| `memory.md` | Memória global. |
| `notebooks/` | Índices, cópias e trechos dos notebooks (RAG). |
| `sessions/` | Conversas salvas. |
| `logs/` | Logs JSONL de requisições, ferramentas e eventos. |
| `browser-profile/` | Perfil do navegador próprio (cookies e logins). |
| `bin/` | Binário instalado e ferramentas auxiliares (llama-server, PDFium). |

Arquivos locais do projeto podem ficar em `./.iam` (por exemplo, `./.iam/memory.md`) e `./.claude`; instruções do projeto podem estar em `IAM.md`, `CLAUDE.md` ou `AGENTS.md`. O IAM também lê recursos de `~/.claude` para compatibilidade.

A maior parte das opções pode ser ajustada em **Ajustes** na interface web; as alterações vão para `config.toml`. Alguns exemplos de configuração aparecem nas seções de [permissões](#agente-ferramentas-e-permissões), [modelos](#modelos-e-provedores) e [RAG](#notebooks-rag-e-memória).

### Chaves e variáveis de ambiente

As chaves de provedores pagos ficam em variáveis de ambiente (veja a lista em [Modelos e provedores](#modelos-e-provedores)). O GitHub pode usar `GITHUB_TOKEN` ou o token do `gh`; ferramentas MCP podem usar variáveis próprias. Nenhuma chave é necessária para usar apenas modelos locais.

## Logs e diagnóstico

- `~/.iam/logs/iam-AAAA-MM-DD.jsonl` registra requisições (modelo, tokens de entrada/saída, tempo até o primeiro token, tokens/s, draft aceito), ferramentas (duração, erro), carregamentos, downloads, visão e OAuth.
- `iam logs -f` acompanha ao vivo e `iam logs --kind request` filtra por tipo. `keep_days` controla a retenção; `[logging] level = "debug"` grava também prompts e respostas completos.
- No terminal, cada resposta mostra o contexto usado em relação à janela, tokens/s e draft aceito; a interface web mostra RAM/VRAM a cada 5 s.
- `iam doctor` verifica dependências; `iam ocr` verifica o OCR; `iam system` mostra CPU, RAM e VRAM; `iam models ps` mostra o que está carregado.
- Em caso de erro do modelo, o IAM informa o motivo e, quando possível, recarrega ou ajusta o contexto automaticamente.

## Segurança e privacidade

- **Local por padrão.** Sessões, memória, notebooks, logs, perfil de navegador e configuração ficam em `~/.iam`. O IAM não exige conta nem serviço central e não inclui telemetria.
- **Modelos locais** não enviam prompts para fora; **provedores pagos** recebem o conteúdo necessário para gerar a resposta (e as ferramentas MCP conectadas recebem o que o agente enviar).
- **Chaves** ficam em variáveis de ambiente, não no repositório. Não compartilhe logs em modo debug: eles podem conter prompts e respostas completas.
- **Permissões:** modos e aprovações reduzem o risco de ações inesperadas, mas não são um sandbox de sistema operacional. Comandos e scripts executados podem alterar arquivos fora do alcance da classificação; use `exec = "ask"` ou `plan` para controle maior.
- **Skills, plugins e MCP de terceiros** rodam com as suas permissões e podem incluir scripts, instruções e ferramentas. Instale apenas de fontes confiáveis e revise o conteúdo.
- **Gauss8D/invram-run:** é um servidor local de terceiros, sem autenticação forte (qualquer chave não vazia é aceita). Mantenha-o em `127.0.0.1`; se usar `0.0.0.0`, proteja a rede. O IAM pode iniciar/parar o runner pelos comandos configurados em Ajustes › Gauss8D (e no auto-start), mas esses comandos são executados como shell no host — configure apenas comandos confiáveis. O toggle "Usar Gauss8D" não encerra o processo; use **Parar runner**.
- **Interface web:** sem autenticação de usuário; use em `localhost` ou rede confiável. Não exponha `iam serve` diretamente à internet.
- **IAM Link:** proteja o endpoint com token e use sobre Tailscale/Headscale ou outra rede confiável; o token autoriza o acesso aos modelos.
- **Navegador:** o modo `usuario` usa seus logins reais; o modo `proprio` mantém um perfil separado em `~/.iam/browser-profile`. Não compartilhe esse perfil.

## Desenvolvimento

### Build e testes

```bash
cargo build --release
cargo test --locked
cargo fmt --check
cargo clippy --all-targets
```

O CI em `.github/workflows/build.yml` roda `cargo test --locked` e `cargo build --release` em Windows e Ubuntu 22.04, publica os binários como artefatos e, em tags `v*`, cria uma release. Para preparar o ambiente no Windows, use o `scripts/instalar.ps1` ou instale Rust e Visual Studio Build Tools manualmente.

### Estrutura do código

```text
src/main.rs        CLI (clap), subcomandos e inicialização
src/agent.rs       loop do agente, contexto, visão automática, compactação, permissões
src/llm.rs         provedores, roteador de requisições e streaming
src/anthropic.rs   API nativa do Claude
src/gguf.rs        leitura de cabeçalhos GGUF e gestão de processos llama-server
src/hub.rs         busca/download no Hugging Face, Ollama e LM Studio
src/modelctl.rs    carregar, descarregar e listar modelos
src/sysmon.rs      RAM, VRAM, CPU e estimativas de memória
src/config.rs      config.toml, presets, papéis e pastas
src/resources.rs   descoberta de skills, agentes, comandos, plugins e MCP
src/prompts.rs     pré-prompts e instruções de sistema
src/mcp.rs         cliente MCP (stdio, HTTP e SSE)
src/connectors.rs  catálogo e OAuth 2.1 dos conectores
src/tools/         ferramentas: arquivos, shell, web, navegador, GitHub, SQL, visão, modelos, meta
src/docs.rs        geração de XLSX/PPTX/DOCX/PDF
src/diagram.rs     geração de diagramas
src/preview.rs     renderização de prévias de documentos
src/notebook.rs    notebooks: ingestão, chunking, embeddings, BM25, OCR e RAG
src/ocr.rs         fallback de OCR (PDFium, Tesseract, visão)
src/memory.rs      memória global/projeto
src/logging.rs     logs JSONL
src/link.rs        IAM Link e integração com LM Link
src/server.rs      API HTTP e servidor da interface web
src/repl.rs        chat no terminal
src/assets.rs      arquivos padrão embutidos no binário
assets/ui.html     interface web (HTML/CSS/JS)
assets/defaults/   skills, agentes, comandos, prompts, MCP e plugin de exemplo
assets/vendor/     bibliotecas JavaScript embutidas (marked, highlight.js, DOMPurify)
assets/icons.zip   ícones Lucide embutidos
scripts/           instaladores, download do llama.cpp e lançador WSL2 do Gauss8D
docs/screenshots/  capturas usadas neste README
```

### Contribuindo

Contribuições são bem-vindas! Abra uma issue para relatar problemas ou propor melhorias e envie um pull request com testes quando aplicável. Antes de abrir o PR, rode `cargo fmt --check` e `cargo test --locked`. Descreva o comportamento observado, o comportamento esperado e o sistema operacional usado.

Para mudanças de interface, inclua uma captura de tela e verifique o tema claro e o escuro. Para mudanças em ferramentas, considere os modos de permissão e atualize a documentação ou as skills relacionadas.

## Limitações conhecidas

- O tool calling depende do modelo. Modelos muito pequenos ou “uncensored” erram o formato com frequência; nesses casos use `tool_format = "xml"` no preset.
- Os hooks do Claude Code (`PreToolUse`, `PostToolUse` etc.) ainda não são executados. Plugins carregam skills, agentes, comandos e MCP.
- A interface web não tem autenticação e foi feita para uso local; não a exponha diretamente à internet.
- PDFs/PNGs de diagramas e o navegador precisam de Chrome ou Edge instalados. A pré-visualização de documentos depende de LibreOffice.
- A busca no DuckDuckGo pode ser limitada temporariamente após muitas consultas; para uso intenso, configure SearXNG ou Brave.
- Sem `roles.embedding`, os notebooks usam apenas BM25 (palavras-chave). A memória não é extraída/consolidada automaticamente e o `chat_search` é por palavra-chave.
- O IAM não é um sandbox de sistema operacional: comandos e scripts rodam com as permissões do usuário. Revise o que o agente vai executar.
- Skills e servidores MCP muito grandes podem consumir bastante contexto; em modelos de janela curta, prefira o perfil `core`, carregue só as skills necessárias e use RAG para documentos extensos.
- O Gauss8D (`invram-run`) roda apenas em Linux/WSL2/Docker; não há runner nativo para Windows. O `serve` do `invram-run` usa 8192 tokens de contexto por padrão — passe `--max-seq-len` para aproveitar janelas maiores. Em 12 GB de VRAM, 1M de contexto é possível, mas consome bastante RAM e tempo de prefill.
- O CI cobre Windows e Ubuntu; macOS não é testado oficialmente.
- A versão `0.1.0` está em desenvolvimento ativo: formatos de configuração e detalhes de interface podem mudar.

## Licença e créditos

Este projeto está licenciado sob a **MIT License**. Veja o arquivo [LICENSE](LICENSE). Copyright © 2026 Ronaldo Segundo Jr.

- **Autor:** [Ronaldo Segundo Jr](https://github.com/ronaldosegundojr)
- **Formato compatível com Claude Code:** agradecimentos ao ecossistema de skills, agentes, comandos, plugins e MCP do Claude Code, que inspirou a estrutura de recursos do IAM. O IAM é um projeto independente, sem afiliação com a Anthropic.
- **Bibliotecas embutidas:** [marked](https://marked.js.org) (MIT), [highlight.js](https://highlightjs.org) (BSD-3-Clause) e [DOMPurify](https://github.com/cure53/DOMPurify) (Apache-2.0/MPL-2.0). Os avisos de licença estão preservados nos arquivos em `assets/vendor/`.
- **Ícones:** [Lucide](https://lucide.dev) (ISC).
- **Gauss8D:** [InVRAM Labs](https://invram.ai) — modelo `Qwen4-35B-A3B-Gauss8D-12GB-1M` (Apache-2.0) e runner `invram-run` (licença própria, free local; veja a seção [Gauss8D](#gauss8d)). O IAM apenas se integra ao endpoint OpenAI-compatível exposto pelo runner.
- **Ferramentas externas:** llama.cpp, LM Studio, Ollama, LibreOffice, Tesseract, PDFium e os servidores MCP são projetos de terceiros, com suas próprias licenças.

Se você usar o IAM para gerar documentos, imagens ou código, verifique as licenças e os direitos de uso do conteúdo produzido. O software é fornecido “como está”, sem garantias; veja [LICENSE](LICENSE).

<p align="center"><sub>Feito com Rust. Abra uma <a href="https://github.com/ronaldosegundojr/IAM/issues">issue</a> para relatar problemas ou sugerir melhorias.</sub></p>
