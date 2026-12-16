---
name: rust
description: Criar e manter projetos Rust (CLIs, servidores axum/tokio, bibliotecas, apps desktop) com cargo, testes, clippy e builds multiplataforma. Use com arquivos .rs, Cargo.toml ou erros do compilador Rust.
---

# Rust

- Novo projeto: `cargo new nome` (binário) ou `cargo new --lib nome`. Dependências: `cargo add crate --features x`.
- Ciclo: `cargo check` (rápido) → `cargo build` → `cargo test` → `cargo clippy -- -D warnings` → `cargo fmt`.
- Leia a mensagem do compilador inteira; ela costuma dizer a correção. Corrija o primeiro erro antes dos outros.
- Erros: `anyhow::Result` em aplicações, `thiserror` em bibliotecas. Evite `unwrap()` fora de testes e protótipos.
- Async: `tokio` (`#[tokio::main]`), HTTP cliente `reqwest`, servidor `axum`, serialização `serde`/`serde_json`, CLI `clap` (derive).
- Multiplataforma: use `std::path::PathBuf`, `dirs` para pastas do usuário, `#[cfg(windows)]` só quando inevitável.
- Release: `cargo build --release`; binário em `target/release/`. Windows a partir do Linux: `cargo build --target x86_64-pc-windows-gnu` (exige o target instalado).
