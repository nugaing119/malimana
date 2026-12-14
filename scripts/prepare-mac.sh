#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
[ "$(uname -s)-$(uname -m)" = Darwin-arm64 ] || { echo "Apple Silicon Mac이 필요합니다." >&2; exit 1; }
case "${1:-4B}" in
  2B|4B|9B) sizes=${1:-4B} ;;
  all) sizes="2B 4B 9B" ;;
  *) echo "Usage: sh scripts/prepare-mac.sh [2B|4B|9B|all]" >&2; exit 2 ;;
esac

root="$PWD/.local"
runtime="$root/runtime"
models="$root/models"
engine="$root/engine"
mkdir -p "$runtime" "$models" "$engine"

. scripts/fetch-verified.sh

tag=$(cat scripts/llama-version)
fetch_verified "$runtime/llama.tar.gz" bd78aa4350c940dbc9b9819acbef32737b8b6b4f6c5364d798f96355828e8cac \
  "https://github.com/ggml-org/llama.cpp/releases/download/$tag/llama-$tag-bin-macos-arm64.tar.gz"
tar -xzf "$runtime/llama.tar.gz" -C "$runtime"
bin="$runtime/llama-$tag"
# Ship only the server and the run-path libraries referenced by this build.
for file in llama-server libllama-server-impl.dylib libllama-common.1.dylib libllama.1.dylib libmtmd.1.dylib libggml.1.dylib libggml-base.1.dylib libggml-metal.1.dylib libggml-blas.1.dylib libggml-cpu.1.dylib libggml-rpc.1.dylib; do
  install -m 755 "$bin/$file" "$engine/$file"
done
install -m 644 "$bin/LICENSE" "$engine/LICENSE"
for size in $sizes; do
  case "$size" in
    2B) rev=f6d5376be1edb4d416d56da11e5397a961aca8ae; hash=aaf42c8b7c3cab2bf3d69c355048d4a0ee9973d48f16c731c0520ee914699223 ;;
    4B) rev=e87f176479d0855a907a41277aca2f8ee7a09523; hash=00fe7986ff5f6b463e62455821146049db6f9313603938a70800d1fb69ef11a4 ;;
    9B) rev=3885219b6810b007914f3a7950a8d1b469d598a5; hash=03b74727a860a56338e042c4420bb3f04b2fec5734175f4cb9fa853daf52b7e8 ;;
  esac
  model="Qwen3.5-$size-Q4_K_M.gguf"
  fetch_verified "$models/$model" "$hash" "https://huggingface.co/unsloth/Qwen3.5-$size-GGUF/resolve/$rev/$model"
done
