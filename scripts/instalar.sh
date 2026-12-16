#!/usr/bin/env bash
# Instalação do IAM no Linux. Uso: bash scripts/instalar.sh
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
BIN="$HOME/.iam/bin"
if ! command -v cargo >/dev/null; then
  echo "Rust não encontrado. Instale com: curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh"
  echo "E as ferramentas de compilação: sudo apt install build-essential pkg-config"
  exit 1
fi
(cd "$ROOT" && cargo build --release)
mkdir -p "$BIN"
cp "$ROOT/target/release/iam" "$BIN/iam"
if ! echo "$PATH" | grep -q "$BIN"; then
  echo "export PATH=\"\$PATH:$BIN\"" >> "$HOME/.bashrc"
  export PATH="$PATH:$BIN"
  echo "Adicionado ao PATH (~/.bashrc): $BIN"
fi
"$BIN/iam" init
[ -d "$HOME/.lmstudio/models" ] && "$BIN/iam" gguf add-dir "$HOME/.lmstudio/models" || true
if ! command -v llama-server >/dev/null && [ ! -x "$BIN/llama-server" ]; then
  read -r -p "Baixar o llama.cpp (llama-server)? [S/n] " r
  if [ "${r:-s}" != "n" ]; then
    kind="ubuntu-x64"
    command -v vulkaninfo >/dev/null && kind="ubuntu-vulkan-x64"
    command -v nvidia-smi >/dev/null && kind="ubuntu-cuda-[0-9.]*-x64"
    url=$(curl -s https://api.github.com/repos/ggml-org/llama.cpp/releases/latest | grep -o "https://[^\"]*bin-$kind.tar.gz" | head -1 || true)
    if [ -n "$url" ]; then
      tmp=$(mktemp -d); mkdir -p "$tmp/x"; curl -L "$url" -o "$tmp/l.tgz" && tar -xzf "$tmp/l.tgz" -C "$tmp/x"
      find "$tmp/x" -type f \( -name 'llama-server' -o -name '*.so*' \) -exec cp {} "$BIN/" \;
      chmod +x "$BIN/llama-server" 2>/dev/null || true
      echo "llama-server instalado em $BIN"
    else
      echo "Baixe em https://github.com/ggml-org/llama.cpp/releases e coloque llama-server em $BIN"
    fi
  fi
fi
# OCR de PDFs escaneados
[ -f "$BIN/libpdfium.so" ] || "$BIN/iam" ocr install || echo "PDFium não baixado (rode depois: iam ocr install)"
command -v tesseract >/dev/null || echo "Para OCR rápido: sudo apt install tesseract-ocr tesseract-ocr-por"
"$BIN/iam" ocr
"$BIN/iam" doctor
echo; echo "Pronto: rode 'iam' (terminal) ou 'iam serve --open' (web)."
