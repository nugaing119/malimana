#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
[ "$(uname -s)-$(uname -m)" = Darwin-arm64 ] || exit 1
case "${1:-model}" in
    engine|model) mode=${1:-model} ;;
    *) echo "Usage: sh scripts/prepare-nemotron-diarization-mac.sh [engine|model]" >&2; exit 2 ;;
esac

. scripts/fetch-verified.sh
cache="$PWD/.local/asr/nemotron-diarization-bench"
engine="$PWD/.local/engine/asr/nemotron"
mkdir -p "$cache" "$engine"
archive="$cache/nemo-speech-macos-aarch64-metal.tar.gz"
fetch_verified "$archive" 97f776f7dfb2c17c591105b1fab5125908ce7ac235d8d34fe0193e47595df326 \
    "https://github.com/NVIDIA/NeMo-Speech.cpp/releases/download/v0.3.1/nemo-speech-0.3.1-macos-aarch64-metal.tar.gz"
scratch=$(mktemp -d "$cache/install.XXXXXX")
trap 'rm -rf "$scratch"' EXIT
tar -xzf "$archive" -C "$scratch"
package="$scratch/nemo-speech-0.3.1-macos-aarch64-metal"
while IFS= read -r file; do
    dest="$engine/$file"
    mkdir -p "$(dirname "$dest")"
    staged=$(mktemp "$(dirname "$dest")/.nemotron.XXXXXX")
    install -m 755 "$package/$file" "$staged"
    mv "$staged" "$dest"
done < scripts/nemotron-runtime-files.txt
mkdir -p "$engine/share/licenses" "$engine/share/nemo-speech"
cp -R "$package/share/licenses/nemo-speech" "$engine/share/licenses/"
install -m 644 "$package/share/nemo-speech/model-index.json" "$engine/share/nemo-speech/model-index.json"
notice="$engine/share/licenses/nemotron-3-diarization"
mkdir -p "$notice"
fetch_verified "$notice/LICENSE" 2ab44b68365473c112f5092211a38f231cb23e50de68b75a13369adbd76a74df \
    "https://raw.githubusercontent.com/OpenMDW/OpenMDW/b26b32b34ad2edcc29a7707abb68dcfb25a538c1/1.1/LICENSE.OpenMDW-1.1"
printf '%s\n' \
    "Nemotron 3 Diarization model weights by NVIDIA (OpenMDW-1.1)." \
    "https://huggingface.co/nvidia/Nemotron-3-Diarization/tree/52a432672732425e4c19765b9fec9b5810e6f4ba" > "$notice/NOTICE"

if [ "$mode" = model ]; then
    models="$PWD/.local/models/diarization/nemotron"
    mkdir -p "$models"
    artifact="Nemotron-3-Diarization.q8_0.gguf"
    digest=08456d9e22cd9a323c0364d98375f3746d6e68507ebb705cd46438c534c7a3a1
    fetch_verified "$cache/$artifact" "$digest" \
        "https://huggingface.co/nvidia/Nemotron-3-Diarization/resolve/52a432672732425e4c19765b9fec9b5810e6f4ba/$artifact?download=true"
    staged=$(mktemp "$models/.nemotron.XXXXXX")
    cp -c "$cache/$artifact" "$staged" || cp "$cache/$artifact" "$staged"
    mv "$staged" "$models/$artifact"
    install -m 644 "$notice/LICENSE" "$models/LICENSE.OpenMDW-1.1"
    install -m 644 "$notice/NOTICE" "$models/NOTICE"
fi
