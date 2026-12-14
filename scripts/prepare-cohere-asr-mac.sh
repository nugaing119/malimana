#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
[ "$(uname -s)-$(uname -m)" = Darwin-arm64 ] || exit 1
case "${1:-2b}" in
    engine|2b) mode=${1:-2b} ;;
    *) echo "Usage: sh scripts/prepare-cohere-asr-mac.sh [engine|2b]" >&2; exit 2 ;;
esac

. scripts/fetch-verified.sh
runtime="$PWD/.local/runtime/cohere-crispasr-0.8.57"
engine="$PWD/.local/engine/asr/cohere"
mkdir -p "$runtime" "$engine"
archive="$runtime/crispasr-macos-arm64.tar.gz"
fetch_verified "$archive" b66466005a270ed7b1a2cb43c98e8815d6de74fbe0e9f4b735dc7a102494e02a \
    "https://github.com/CrispStrobe/CrispASR/releases/download/v0.8.57/crispasr-macos-arm64.tar.gz"
staged=$(mktemp -d "$runtime/stage.XXXXXX")
trap 'rm -rf "$staged"' EXIT
tar -xzf "$archive" -C "$staged" \
    crispasr-macos-arm64/crispasr crispasr-macos-arm64/libc2pa_c.dylib \
    crispasr-macos-arm64/LICENSE crispasr-macos-arm64/THIRD_PARTY_NOTICES.txt
bundle="$staged/crispasr-macos-arm64"
chmod 644 "$bundle/LICENSE" "$bundle/THIRD_PARTY_NOTICES.txt"
install -m 644 native/licenses/sherpa-onnx-LICENSE "$bundle/Cohere-model-APACHE-2.0"
printf '%s\n' \
    "Cohere Transcribe 2 weights by Cohere and Cohere Labs (Apache-2.0)." \
    "https://huggingface.co/CohereLabs/cohere-transcribe-2.0" \
    "Q8_0 GGUF conversion by cstr, revision 2965d8452a2b9f951439f66bc287ec469a4118af." \
    "https://huggingface.co/cstr/cohere-transcribe-2.0-GGUF" > "$bundle/Cohere-model-NOTICE"
for file in libc2pa_c.dylib LICENSE THIRD_PARTY_NOTICES.txt Cohere-model-APACHE-2.0 Cohere-model-NOTICE crispasr; do
    mv "$bundle/$file" "$engine/$file"
done

if [ "$mode" = 2b ]; then
    models="$PWD/.local/models/cohere-asr"
    mkdir -p "$models"
    fetch_verified "$models/cohere-transcribe-2-q8_0.gguf" \
        4f9e7fa9b5af1f4f993d6984f2218ffa38502a8578dc821f99aecefbea561820 \
        "https://huggingface.co/cstr/cohere-transcribe-2.0-GGUF/resolve/2965d8452a2b9f951439f66bc287ec469a4118af/cohere-transcribe-2-q8_0.gguf?download=true"
fi
