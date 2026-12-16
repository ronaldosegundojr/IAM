//! Testes unitários das partes sem rede.

#[cfg(test)]
mod t {
    use crate::agent::{parse_xml_calls, strip_think};
    use crate::types::{FunctionCall, Message, ToolCall};
    use serde_json::json;

    #[test]
    fn xml_tool_calls() {
        let (clean, calls) = parse_xml_calls("vou ler <tool_call>{\"name\": \"read_file\", \"arguments\": {\"path\": \"a.txt\"}}</tool_call> pronto");
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].function.name, "read_file");
        assert!(calls[0].function.arguments.contains("a.txt"));
        assert!(!clean.contains("tool_call"));
        // vírgula sobrando e "parameters"
        let (_, c2) = parse_xml_calls(
            "<tool_call>{\"name\":\"bash\",\"parameters\":{\"command\":\"ls\",},}</tool_call>",
        );
        assert_eq!(c2[0].function.name, "bash");
    }

    #[test]
    fn llama_bare_json_calls() {
        let names = vec!["write_file".to_string()];
        let c = crate::agent::parse_bare_json_calls(
            "{\"name\": \"write_file\", \"parameters\": {\"path\": \"a\", \"content\": \"b\"}}",
            &names,
        )
        .unwrap();
        assert_eq!(c[0].function.name, "write_file");
        assert!(crate::agent::parse_bare_json_calls("{\"name\": \"rm_rf\"}", &names).is_none());
        assert!(crate::agent::parse_bare_json_calls("texto normal", &names).is_none());
    }

    #[test]
    fn think_removed() {
        assert_eq!(strip_think("<think>abc\ndef</think>\nResposta"), "Resposta");
    }

    #[test]
    fn anthropic_conversion_groups_tool_results() {
        let msgs = vec![
            Message::system("sys"),
            Message::user("oi"),
            Message::assistant(
                "",
                Some(vec![
                    ToolCall {
                        id: "a".into(),
                        kind: "function".into(),
                        function: FunctionCall {
                            name: "x".into(),
                            arguments: "{}".into(),
                        },
                    },
                    ToolCall {
                        id: "b".into(),
                        kind: "function".into(),
                        function: FunctionCall {
                            name: "y".into(),
                            arguments: "{\"k\":1}".into(),
                        },
                    },
                ]),
            ),
            Message::tool("a", "x", "r1"),
            Message::tool("b", "y", "r2"),
        ];
        let (system, out) = crate::anthropic::convert(&msgs);
        assert_eq!(system, "sys");
        assert_eq!(out.len(), 3);
        assert_eq!(out[1]["content"][1]["type"], "tool_use");
        assert_eq!(out[1]["content"][1]["input"]["k"], 1);
        assert_eq!(out[2]["content"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn presets_match_by_glob() {
        let cfg = crate::config::Config::default();
        assert_eq!(cfg.preset_for("qwen/Qwen3-Coder-30B-A3B").top_k, Some(20));
        assert_eq!(cfg.preset_for("openai/gpt-oss-20b").temperature, Some(1.0));
        assert!(cfg.preset_for("mistral-7b").temperature.is_none());
    }

    #[test]
    fn mermaid_er_and_svg() {
        let spec = json!({"type":"er","tables":[{"name":"a","columns":[{"name":"id","type":"INT","pk":true}]},{"name":"b","columns":[{"name":"id","pk":true},{"name":"a_id","fk":"a.id"}]}]});
        let m = crate::diagram::to_mermaid(&spec);
        assert!(m.contains("erDiagram") && m.contains("a ||--o{ b"));
        let svg = crate::diagram::render_svg(&spec).unwrap();
        assert!(svg.starts_with("<svg") && svg.contains(">a<") && svg.contains(">b<"));
    }

    #[test]
    fn markdown_chart_and_callout() {
        let pal = crate::docs::palette(Some("esmeralda"));
        let h = crate::docs::markdown_to_html("> **Atenção:** cuidado\n\n```chart\n{\"type\":\"bar\",\"labels\":[\"a\"],\"values\":[1]}\n```\n", &pal);
        assert!(h.contains("callout warn"));
        assert!(h.contains("<svg"));
    }

    #[test]
    fn xlsx_roundtrip() {
        let dir = std::env::temp_dir().join("iam-test-xlsx");
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("t.xlsx");
        crate::docs::build_xlsx(
            &json!({"sheets":[{"name":"S","columns":[{"header":"Nome"},{"header":"Valor","format":"currency"}],"rows":[["a",10],["b",5.5]],"totals":{"Valor":"sum"}}]}),
            &p,
        )
        .unwrap();
        let txt = crate::docs::read_spreadsheet(&p, 50).unwrap();
        assert!(txt.contains("Nome | Valor") && txt.contains("15.5"));
    }
}

#[cfg(test)]
mod contexto_e_carregamento {
    #[test]
    fn config_do_usuario_e_preset_cloudroom() {
        let txt = r#"
[models]
gpu_layers = -1
parallel = 1

[[model_presets]]
match = "*cloudroom*"
context_length = 65536
flash_attention = true
server_args = ["--load-mode", "mmap", "--lazy-mode", "on", "-ot", "per_layer_token_embd=CPU", "-ctk", "q8_0", "-ctv", "q8_0"]

[[model_presets]]
match = "*qwen4*"
context_length = 65536
"#;
        let cfg: crate::config::Config = toml::from_str(txt).unwrap();
        assert_eq!(cfg.models.gpu_layers, -1);
        assert_eq!(cfg.models.parallel, 1);
        let p = cfg.preset_for("gguf:davidondrej/Qwen4-35B-A3B-Cloudroom-GGUF/Qwen4-35B-A3B-Cloudroom-2bit");
        assert_eq!(p.pattern, "*cloudroom*");
        assert_eq!(p.context_length, Some(65536));
        assert!(p.server_args.contains(&"per_layer_token_embd=CPU".to_string()));
        let q = cfg.preset_for("gguf:AtomicChat/Qwen4-35B-A3B-Uncensored-GGUF/Qwen4-35B-A3B-Uncensored-AD-Q4_K_M");
        assert_eq!(q.pattern, "*qwen4*");
    }

    #[test]
    fn filtra_opcoes_desconhecidas() {
        let help = "-m, --model FNAME\n--load-mode MODE\n-ot, --override-tensor\n-ctk, --cache-type-k\n--fit [on|off]";
        let args: Vec<String> = ["--load-mode", "mmap", "--lazy-mode", "on", "-ot", "per_layer_token_embd=CPU", "-ctk", "q8_0", "--nova=1"]
            .iter().map(|s| s.to_string()).collect();
        let (keep, skip) = crate::gguf::filter_server_args(help, &args);
        assert_eq!(keep, vec!["--load-mode", "mmap", "-ot", "per_layer_token_embd=CPU", "-ctk", "q8_0"]);
        assert_eq!(skip, vec!["--lazy-mode", "on", "--nova=1"]);
        // sem ajuda disponível, passa tudo
        assert_eq!(crate::gguf::filter_server_args("", &args).0.len(), args.len());
    }

    #[test]
    fn corta_saida_longa_mantendo_inicio_e_fim() {
        let s = "á".repeat(5000);
        let r = crate::agent::head_tail(&s, 1000);
        assert!(r.len() < 1300 && r.contains("cortados pelo IAM"));
        assert_eq!(crate::agent::head_tail("curto", 1000), "curto");
    }
}

#[cfg(test)]
mod gpu_ram_visao {
    #[test]
    fn interpreta_opcoes() {
        use crate::modelctl::{parse_layers, parse_moe, parse_vision};
        assert_eq!(parse_layers("auto").unwrap(), -1);
        assert_eq!(parse_layers("all").unwrap(), 999);
        assert_eq!(parse_layers("cpu").unwrap(), 0);
        assert_eq!(parse_layers("20").unwrap(), 20);
        assert_eq!(parse_moe("all").unwrap(), -1);
        assert_eq!(parse_moe("12").unwrap(), 12);
        assert_eq!(parse_vision("off").unwrap(), Some(false));
        assert_eq!(parse_vision("auto").unwrap(), None);
        assert!(parse_layers("muito").is_err());
    }

    #[test]
    fn modelo_de_visao_respeita_chaves() {
        let mut cfg = crate::config::Config::default();
        cfg.roles.vision = Some("gguf:gemma-4-12B".into());
        assert_eq!(cfg.vision_model_for("gguf:qwen4").as_deref(), Some("gguf:gemma-4-12B"));
        cfg.update_preset_for("gguf:qwen4", |p| p.vision = Some(true));
        assert_eq!(cfg.vision_model_for("gguf:qwen4").as_deref(), Some("gguf:qwen4"));
        cfg.roles.vision_enabled = false;
        assert_eq!(cfg.vision_model_for("gguf:qwen4"), None);
    }

    #[test]
    fn update_preset_altera_o_que_casa() {
        let mut cfg = crate::config::Config::default();
        cfg.model_presets.insert(0, crate::config::ModelPreset { pattern: "*cloudroom*".into(), temperature: Some(0.6), ..Default::default() });
        cfg.update_preset_for("gguf:x/Qwen4-Cloudroom-2bit", |p| { p.gpu_layers = Some(30); p.cpu_moe = Some(10) });
        let p = cfg.preset_for("gguf:x/Qwen4-Cloudroom-2bit");
        assert_eq!((p.pattern.as_str(), p.gpu_layers, p.cpu_moe, p.temperature), ("*cloudroom*", Some(30), Some(10), Some(0.6)));
    }
}

#[cfg(test)]
mod compactacao {
    use crate::types::{FunctionCall, Message, Role, ToolCall};

    fn call(id: &str) -> Message {
        Message::assistant(
            "",
            Some(vec![ToolCall {
                id: id.into(),
                kind: "function".into(),
                function: FunctionCall {
                    name: "bash".into(),
                    arguments: "{}".into(),
                },
            }]),
        )
    }
    fn result(id: &str) -> Message {
        Message::tool(id, "bash", "ok")
    }

    #[test]
    fn corte_sempre_em_fronteira_valida() {
        let mut msgs = vec![Message::user("pedido")];
        for i in 0..12 {
            msgs.push(call(&i.to_string()));
            msgs.push(result(&i.to_string()));
        }
        let cut = crate::agent::compact_cut(&msgs, 6).expect("deve haver um corte seguro");
        assert!(cut > 1);
        assert!(matches!(msgs[cut].role, Role::User | Role::Assistant));
        assert!(msgs[cut - 1].tool_calls.is_none(), "não pode cortar entre uma chamada e seu resultado");
    }

    #[test]
    fn laco_de_ferramentas_sem_novo_usuario_e_compactavel() {
        // o caso do bug: só uma mensagem do usuário e dezenas de passos de ferramenta.
        // O corte antigo (antes da última mensagem do usuário) só resumia o prefixo a cada turno.
        let mut msgs = vec![Message::user("analise a planilha e gere o xlsx novo")];
        for i in 0..30 {
            msgs.push(call(&i.to_string()));
            msgs.push(result(&i.to_string()));
        }
        let cut = crate::agent::compact_cut(&msgs, 8).expect("deve compactar o meio do laço");
        assert!(cut > 3, "o corte precisa entrar no histórico de ferramentas ({cut})");
        assert!(msgs.len() - cut >= 8);
    }

    #[test]
    fn sem_corte_seguro_nao_compacta() {
        // resultados de ferramenta sem o assistente que os chamou não podem virar começo do trecho mantido
        let msgs = vec![result("a"), result("b"), result("c"), result("d")];
        assert_eq!(crate::agent::compact_cut(&msgs, 2), None);
    }
}

#[cfg(test)]
mod titulos {
    use crate::types::Message;

    #[test]
    fn handoff_nao_vira_titulo_e_renomear_e_preservado() {
        let msgs = vec![
            Message::user("[Resumo da conversa anterior]\n# Handoff — resumo para continuação\n..."),
            Message::assistant("Entendido", None),
            Message::user("gere o .xlsx novo"),
        ];
        let resumo = "[Resumo da conversa anterior]\n# Handoff — resumo para continuação\n...";
        assert_eq!(crate::session::next_title(&msgs, Some(resumo)), "gere o .xlsx novo");
        assert_eq!(crate::session::next_title(&msgs, None), "gere o .xlsx novo");
        assert_eq!(crate::session::next_title(&msgs, Some("Meu projeto")), "Meu projeto");
        assert_eq!(
            crate::session::next_title(&[Message::user("uma pergunta\ncom quebra")], None),
            "uma pergunta com quebra"
        );
        // se só sobrou o resumo da compactação, o título usa o começo dele em vez de ficar vazio
        let so_resumo = vec![Message::user("[Resumo automático do histórico (compactação)]\n## Objetivo\nfazer o xlsx")];
        assert!(crate::session::next_title(&so_resumo, None).starts_with("## Objetivo"));
    }
}

#[cfg(test)]
mod memoria_e_entrega {
    #[test]
    fn entrega_detectada_para_xlsx_mas_nao_para_resumo() {
        let d = crate::agent::detect_deliverable(
            "Gere o .xlsx novo com base nas informações que possui | melhorado",
        )
        .expect("pedido de xlsx deve ser detectado");
        assert_eq!(d.tool, "create_xlsx");
        assert!(crate::agent::detect_deliverable("Leia o .xlsx e me explique o que tem").is_none());
        assert!(crate::agent::detect_deliverable("Gere um resumo do .xlsx").is_none());
        assert_eq!(
            crate::agent::detect_deliverable("Crie um documento Word com o plano").unwrap().tool,
            "create_docx"
        );
        assert_eq!(
            crate::agent::detect_deliverable("Crie uma apresentação em pptx").unwrap().tool,
            "create_pptx"
        );
        assert_eq!(
            crate::agent::detect_deliverable("create a new xlsx from this data").unwrap().tool,
            "create_xlsx"
        );
    }

    #[test]
    fn memoria_do_projeto_adiciona_remove_e_troca() {
        let dir = std::env::temp_dir().join(format!("iam-mem-test-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        crate::memory::add("projeto", &dir, "Prefere respostas curtas").unwrap();
        assert!(crate::memory::list("projeto", &dir).unwrap().contains("respostas curtas"));
        crate::memory::replace("projeto", &dir, "curtas", "diretas").unwrap();
        assert!(crate::memory::list("projeto", &dir).unwrap().contains("respostas diretas"));
        crate::memory::remove("projeto", &dir, "diretas").unwrap();
        assert!(!crate::memory::list("projeto", &dir).unwrap().contains("respostas"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod gauss8d {
    use crate::config::Config;
    use crate::llm::{GenParams, Router};

    #[test]
    fn toggle_controla_o_provider() {
        let mut cfg = Config::default();
        assert!(!cfg.gauss8d.enabled);
        assert!(!Router::from_config(&cfg)
            .endpoints
            .iter()
            .any(|e| e.name == "gauss8d"));

        cfg.gauss8d.enabled = true;
        let router = Router::from_config(&cfg);
        let ep = router
            .endpoints
            .iter()
            .find(|e| e.name == "gauss8d")
            .expect("provider gauss8d ativo");
        assert_eq!(ep.base_url, "http://127.0.0.1:8088/v1");
        assert_eq!(ep.kind, "openai");
    }

    #[test]
    fn defaults_de_contexto_e_presenca() {
        let cfg = Config::default();
        assert_eq!(cfg.gauss8d.context_length, 131_072);
        assert_eq!(cfg.gauss8d.presence_penalty, 1.0);
        assert_eq!(cfg.gauss8d.engram, "none");
        assert!(!cfg.gauss8d.auto_start);
        assert!(cfg.gauss8d.start_command.is_empty());
        assert!(cfg.gauss8d.stop_command.is_empty());
        assert_eq!(cfg.context_for("invram-g8d-local", "gauss8d"), 131_072);
        assert_eq!(
            cfg.presence_penalty_for("invram-g8d-local", "gauss8d"),
            Some(1.0)
        );

        // Outros providers continuam usando a janela global e não herdam o padrão do Gauss8D.
        assert_eq!(cfg.context_for("outro-modelo", "lmstudio"), cfg.context_window);
        assert_eq!(cfg.presence_penalty_for("outro-modelo", "lmstudio"), None);

        let p = GenParams::for_model_with_provider(&cfg, "invram-g8d-local", "gauss8d");
        assert_eq!(p.presence_penalty, Some(1.0));
        let p = GenParams::for_model_with_provider(&cfg, "outro-modelo", "lmstudio");
        assert_eq!(p.presence_penalty, None);
    }

    #[test]
    fn comando_do_runner_troca_placeholders() {
        let mut cfg = Config::default();
        cfg.gauss8d.context_length = 500_000;
        cfg.gauss8d.engram = "full".into();
        let out = crate::server::expand_gauss8d_command(
            "iniciar.ps1 -Engram {engram} -MaxSeqLen {max_seq_len} -Ctx {context_length}",
            &cfg.gauss8d,
        );
        assert_eq!(out, "iniciar.ps1 -Engram full -MaxSeqLen 500000 -Ctx 500000");
    }

    #[test]
    fn normalize_e_presets() {
        let mut cfg: Config = toml::from_str(
            r#"
[gauss8d]
enabled = true
context_length = 2000000
presence_penalty = 3.0
base_url = " http://127.0.0.1:8088/v1/ "
"#,
        )
        .unwrap();
        cfg.gauss8d.normalize();
        assert_eq!(cfg.gauss8d.context_length, 1_000_000);
        assert_eq!(cfg.gauss8d.presence_penalty, 2.0);
        assert_eq!(cfg.gauss8d.base_url, "http://127.0.0.1:8088/v1");

        cfg.gauss8d.base_url = "http://127.0.0.1:8088".into();
        cfg.gauss8d.normalize();
        assert_eq!(cfg.gauss8d.base_url, "http://127.0.0.1:8088/v1");

        // Preset explícito do modelo tem prioridade sobre o padrão do provider.
        cfg.model_presets.push(crate::config::ModelPreset {
            pattern: "*g8d*".into(),
            context_length: Some(262_144),
            presence_penalty: Some(0.5),
            ..Default::default()
        });
        assert_eq!(cfg.context_for("invram-g8d-local", "gauss8d"), 262_144);
        assert_eq!(
            cfg.presence_penalty_for("invram-g8d-local", "gauss8d"),
            Some(0.5)
        );
    }
}

#[cfg(test)]
mod uncensored {
    use crate::config::Config;

    #[test]
    fn defaults_e_parse_do_modo() {
        let cfg = Config::default();
        assert!(!cfg.uncensored.enabled);
        assert_eq!(cfg.uncensored.prompt, "uncensored");
        assert!(cfg.uncensored.chat_model.is_empty());
        assert!(cfg.uncensored.agent_model.is_empty());

        let mut cfg: Config = toml::from_str(
            r#"
[uncensored]
enabled = true
prompt = "uncensored"
chat_model = "gguf:exemplo/uncensored"
agent_model = "gauss8d::invram-g8d-local"
free_vram_on_switch = true
"#,
        )
        .unwrap();
        cfg.uncensored.normalize();
        assert!(cfg.uncensored.enabled);
        assert_eq!(cfg.uncensored.chat_model, "gguf:exemplo/uncensored");
        assert_eq!(cfg.uncensored.agent_model, "gauss8d::invram-g8d-local");
        assert!(cfg.uncensored.free_vram_on_switch);
    }

    #[test]
    fn prompt_uncensored_embutido() {
        let prompts: Vec<&str> = crate::assets::DEFAULTS
            .iter()
            .filter_map(|(path, _)| path.strip_prefix("prompts/"))
            .collect();
        assert!(prompts.contains(&"uncensored.md"));
    }
}

#[cfg(test)]
mod edicao_de_mensagem {
    use crate::types::Message;

    #[test]
    fn editar_descarta_a_mensagem_e_o_que_veio_depois() {
        let mut msgs = vec![
            Message::user("primeira"),
            Message::assistant("resposta 1", None),
            Message::user("segunda"),
            Message::assistant("resposta 2", None),
            Message::user("terceira"),
        ];
        // Editar a segunda mensagem do usuário: sobra só a primeira + resposta 1.
        assert!(crate::server::truncate_for_user_edit(&mut msgs, 1));
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[0].role, crate::types::Role::User);
        // Editar a primeira: esvazia o histórico antes do novo envio.
        assert!(crate::server::truncate_for_user_edit(&mut msgs, 0));
        assert!(msgs.is_empty());
        // Ordinal inexistente não altera nada.
        assert!(!crate::server::truncate_for_user_edit(&mut msgs, 0));
    }
}

#[cfg(test)]
mod lacos {
    #[test]
    fn recuperacao_de_laco_preserva_as_ferramentas_de_entrega() {
        for t in [
            "create_xlsx",
            "create_docx",
            "create_pptx",
            "create_pdf",
            "create_diagram",
            "preview_document",
            "skill",
            "ask_user",
        ] {
            assert!(
                !crate::agent::EXPLORATION_TOOLS.contains(&t),
                "a ferramenta de entrega {t} não pode ser bloqueada"
            );
        }
        for t in ["bash", "read_file", "write_file", "glob", "task"] {
            assert!(
                crate::agent::EXPLORATION_TOOLS.contains(&t),
                "a ferramenta de exploração {t} precisa poder ser bloqueada"
            );
        }
    }
}
