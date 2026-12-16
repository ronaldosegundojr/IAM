---
name: scripts-windows
description: Como criar arquivos de texto e scripts que funcionam no Windows e no Linux - .bat, .cmd, .ps1, .sh, .txt, .csv, .md, .json - com codificação, quebras de linha, acentos e teste. Use ao criar ou editar scripts e arquivos de texto.
---

# Scripts e arquivos de texto sem surpresa

Crie arquivos SEMPRE com `write_file` (com `append: true` para partes de arquivos grandes). Nunca use `echo >`, `Set-Content`, `Out-File` ou `Get-Content | Set-Content` para criar ou juntar arquivos: no Windows PowerShell 5.1 isso corrompe os acentos.

O `write_file` já ajusta a codificação pelo tipo:
| Tipo | O que o IAM faz | Por quê |
|---|---|---|
| `.bat` / `.cmd` | quebras de linha CRLF; acrescenta `chcp 65001 >nul` se houver acentos | o cmd.exe lê LF e acentos errado |
| `.ps1` | UTF-8 com BOM quando há acentos | o PowerShell 5.1 lê UTF-8 sem BOM como ANSI |
| `.csv` | UTF-8 com BOM quando há acentos | o Excel abre os acentos certo |
| `.sh`, `.py`, `.js`, `.json`, `.md`, `.txt` | UTF-8 sem BOM, LF | padrão |

## .bat / .cmd
- Comece com `@echo off` e, se mudar variáveis, `setlocal EnableExtensions`.
- Caminhos com espaço sempre entre aspas: `"%USERPROFILE%\Desktop\minha pasta"`.
- Teste erros: `if errorlevel 1 (echo Falhou & exit /b 1)`.
- Pausa só se o usuário for dar duplo clique: `pause` no final.

## .ps1
- Parâmetros no topo com `param(...)`; `$ErrorActionPreference = 'Stop'`.
- Para rodar: `powershell -ExecutionPolicy Bypass -File .\script.ps1`.
- Arquivos lidos ou gravados pelo script: `-Encoding utf8` sempre.

## .sh
- `#!/usr/bin/env bash` e `set -euo pipefail`; depois de criar, `chmod +x script.sh`.

## .csv
- Separador `;` se o usuário usa Excel em português (vírgula decimal); `,` para sistemas e Python.
- Cabeçalho na primeira linha; datas AAAA-MM-DD.

## .txt / .md
- Linhas de até ~100 caracteres; títulos com `#` em Markdown; listas com `-`.

## Teste antes de entregar
Rode o script uma vez com `bash` (no Windows ele roda no PowerShell) e mostre a saída. Para .bat use `cmd /c script.bat`. Se der erro, corrija antes de entregar.
