---
name: dependencias
description: O que fazer quando falta um programa ou biblioteca (LibreOffice, Python, python-pptx, python-docx, Tesseract, Node, Git) - verificar o sistema, perguntar ao usuário e instalar com o comando certo para Windows, Linux ou macOS.
---

# Quando falta algo instalado

1. **Descubra o que falta e em qual sistema**: chame `check_environment` (com `names` se for só um item). Ele mostra o sistema operacional, os gerenciadores de pacote e o comando certo para cada item.
2. **Peça para instalar**: chame `install_dependency` com `name` e `reason` (para que você precisa). Ele SEMPRE pergunta ao usuário, em qualquer modo de permissão, mostrando tamanho e comando.
3. **Respeite a resposta**:
   - Sim: ele instala e confere. Depois tente de novo o que tinha falhado.
   - Não, ou sem resposta: siga sem isso e diga no final o que ficou de fora e por quê.
   - No Linux, comandos com `sudo` precisam de senha: o IAM não digita senha. Mostre o comando para o usuário rodar e espere ele avisar.
4. **Nunca** instale escondido com `pip install`, `npm install -g`, `winget`, `apt` ou `brew` direto pelo terminal.

| Item | Para quê |
|---|---|
| libreoffice | prévia e revisão visual de pptx/docx/xlsx |
| python | geradores de pptx/docx e scripts |
| python-pptx / python-docx | create_pptx / create_docx |
| openpyxl | ler e editar planilhas existentes |
| pdfium / pymupdf | transformar PDF em imagens |
| tesseract | OCR de PDF escaneado |
| node / git | projetos JavaScript e repositórios |

Se uma ferramenta responder "DEPENDÊNCIA AUSENTE", siga estes passos para o item que ela indicar.
