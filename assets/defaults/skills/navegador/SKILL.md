---
name: navegador
description: Usa o navegador Chrome/Edge do IAM (próprio com ou sem janela/headless, ou o seu já aberto) para abrir sites, formulários, painéis, testar e tirar prints. Use quando web_fetch não bastar ou o usuário pedir para fazer algo em um site.
---

# Navegador

Fluxo: `browser` navigate{url} → elements (lista numerada) → click{index} / type{index,text,submit} → text para ler o resultado.

## Qual navegador

- `mode: "proprio"` (padrão): o IAM abre o próprio Chrome/Edge com o perfil em ~/.iam/browser-profile. Na primeira vez o usuário pode precisar fazer login nos sites; os logins ficam salvos nesse perfil.
- `mode: "usuario"`: usa o Chrome/Edge que o usuário já tem aberto, com os logins dele, sem extensão. O IAM trabalha numa aba nova. Requisito: Chrome 144+ com chrome://inspect/#remote-debugging ativado; o navegador pede permissão na primeira conexão.
- `action: "status"` mostra quais modos estão disponíveis. Se o modo usuario não estiver pronto, explique ao usuário os passos que o status mostra, ou use o próprio.

## Headless (sem janela)

- O headless é uma opção do navegador **próprio** do IAM: fica em **Ajustes › Agente › Navegador próprio sem janela** ou em `browser.headless = true` no `config.toml`. Quando ligado, `browser{action:"navigate"}` abre o Chrome/Edge com `--headless=new`, usando o mesmo perfil `~/.iam/browser-profile` (os logins continuam salvos).
- Use `mode: "proprio"` (ou o padrão) para headless. O modo `usuario` usa o Chrome/Edge já aberto do usuário, portanto não é headless.
- `browser{action:"status"}` mostra "sem janela" quando o headless está ligado. Se uma janela do navegador do IAM já estiver aberta na porta `browser.debug_port`, feche-a antes de ativar o headless (ou reinicie o IAM).
- Serve para automação, testes, prints e páginas que não precisam de janela. Se o usuário pedir "Chrome headless" e a opção estiver desligada, avise onde ligar em **Ajustes › Agente**.
- Use o navegador próprio em headless quando `web_fetch` falhar por 403/429/"ative JavaScript" em página pública. Login, CAPTCHA ou paywall: peça ao usuário, não tente contornar.

## Cuidados

- Depois de cada clique que muda a página, rode `elements` de novo (os índices mudam).
- Antes de enviar formulários, comprar, publicar, enviar mensagens ou apagar algo, confirme com `ask_user`.
- Nunca digite senhas, números de cartão ou documentos: peça para o usuário fazer essa parte na janela do navegador.
- No navegador do usuário, não feche nem altere abas que ele abriu; use `close_tab` só na aba que você criou.
- Use `screenshot` quando precisar mostrar algo ao usuário; o caminho do PNG volta no resultado.
- Para programas fora do navegador, a ferramenta é `desktop` (tela, mouse, teclado).
