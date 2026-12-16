---
name: visao
description: Trabalhar com imagens usando o modelo de visão (prints, fotos, documentos escaneados, gráficos, telas). Use quando a tarefa envolver ver, ler ou comparar imagens.
---

# Visão

- O modelo principal pode não enxergar imagens. A ferramenta `vision` manda as imagens para o modelo de visão configurado (`iam models role vision <modelo>`), que é carregado ao lado do principal, e devolve texto.
- Faça perguntas específicas: "transcreva a tabela", "qual o valor total na nota fiscal?", "que erro aparece no print?".
- Várias imagens na mesma chamada permitem comparação ("o que mudou entre a imagem 1 e a 2?").
- Navegador: `browser` action=screenshot gera o PNG; depois `vision` com o caminho.
- Documentos longos escaneados: uma página por chamada, juntando os textos no final.
