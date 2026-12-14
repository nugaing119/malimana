#!/bin/sh
# Build-time only. The installed application uses native C API libraries.
set -eu
cd "$(dirname "$0")/.."
[ "$(uname -s)-$(uname -m)" = Darwin-arm64 ] || exit 1
case "${1:-0.6b}" in
    engine) sizes="" ;;
    0.6b|1.7b) sizes=${1:-0.6b} ;;
    all) sizes="0.6b 1.7b" ;;
    *) echo "Usage: sh scripts/prepare-qwen-asr-mac.sh [engine|0.6b|1.7b|all]" >&2; exit 2 ;;
esac
. scripts/fetch-verified.sh
runtime="$PWD/.local/runtime"
engine="$PWD/.local/engine/asr/qwen"
mkdir -p "$runtime" "$engine"
wheel="$runtime/sherpa-core-2.0.3-arm64.whl"
fetch_verified "$wheel" ca19ab0ae8c78b9a0a987ebd1aa69b73e3b7490733646e831db46260dab85316 \
 "https://files.pythonhosted.org/packages/f1/36/0c887684a033f6de0a5e3c0e7a244330fd1fb1a89a9917da70aff4ff6e59/sherpa_onnx_core-2.0.3-py3-none-macosx_11_0_arm64.whl"
sdk="$runtime/sherpa-sdk-2.0.3"
mkdir -p "$sdk"
unzip -oq "$wheel" 'sherpa_onnx/include/*' 'sherpa_onnx/lib/*.dylib' -d "$sdk"
for lib in libonnxruntime.dylib libsherpa-onnx-c-api.dylib; do
  install -m 755 "$sdk/sherpa_onnx/lib/$lib" "$engine/$lib"
done
install -m 644 native/licenses/* "$engine/"
xcrun clang++ -std=c++17 -fobjc-arc -O2 native/qwen-asr.mm -I "$sdk/sherpa_onnx/include" \
  -L "$engine" -lsherpa-onnx-c-api -Wl,-rpath,@executable_path -framework AVFoundation -framework Foundation -o "$engine/qwen-asr"
# Keep the automatic worker fingerprint compatible with saved jobs.
xcrun clang++ -std=c++17 -fobjc-arc -O2 -DMALIMANA_QWEN_LANGUAGE native/qwen-asr.mm -I "$sdk/sherpa_onnx/include" \
  -L "$engine" -lsherpa-onnx-c-api -Wl,-rpath,@executable_path -framework AVFoundation -framework Foundation -o "$engine/qwen-asr-language"
xcrun clang++ -std=c++17 -O2 native/diarize.cpp -I "$sdk/sherpa_onnx/include" \
  -L "$engine" -lsherpa-onnx-c-api -Wl,-rpath,@executable_path -o "$engine/diarize"

for size in $sizes; do
  target="$PWD/.local/models/qwen-asr/$size"
  if [ "$size" = 0.6b ]; then
    cached="$PWD/.local/asr/sherpa-onnx-qwen3-asr-0.6B-int8-2026-03-25"
  else
    cached="$PWD/.local/asr/sherpa-onnx-qwen3-asr-1.7B-int8"
  fi
  while read -r variant file checksum; do
    [ "$variant" = "$size" ] || continue
    dest="$target/$file"
    mkdir -p "$(dirname "$dest")"
    if [ -f "$dest" ] && [ "$(shasum -a 256 "$dest" | cut -d' ' -f1)" = "$checksum" ]; then continue; fi
    if [ "$size" = 0.6b ] && { [ ! -f "$cached/$file" ] || [ "$(shasum -a 256 "$cached/$file" | cut -d' ' -f1)" != "$checksum" ]; }; then
      archive="$PWD/.local/asr/qwen.tar.bz2"
      mkdir -p "$PWD/.local/asr"
      fetch_verified "$archive" 393f8a14e2f5fb96746aaab342997a40641001fbd5bf9592a080a8329178ee96 \
        "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-qwen3-asr-0.6B-int8-2026-03-25.tar.bz2"
      tar -xjf "$archive" -C "$PWD/.local/asr"
    fi
    if [ -f "$cached/$file" ] && [ "$(shasum -a 256 "$cached/$file" | cut -d' ' -f1)" = "$checksum" ]; then
      staged=$(mktemp "$dest.XXXXXX")
      cp -c "$cached/$file" "$staged" || cp "$cached/$file" "$staged"
      mv "$staged" "$dest"
    elif [ "$size" = 1.7b ]; then
      fetch_verified "$dest" "$checksum" "https://huggingface.co/thieunv/sherpa-onnx-qwen3-asr-1.7B-int8/resolve/69eb686fd94a4a865bb5340a3d6ac0d7f1fec0d5/$file"
    else
      echo "Invalid Qwen3-ASR 0.6B model pack: $file" >&2; exit 1
    fi
  done < scripts/qwen-asr-files.tsv
done
