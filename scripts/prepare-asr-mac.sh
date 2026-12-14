#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
[ "$(uname -s)-$(uname -m)" = Darwin-arm64 ] || { echo "Apple Silicon Mac이 필요합니다." >&2; exit 1; }
mode=${1:-small}
case "$mode" in
  engine|live-engine|turbo-fp16|medium-q5) variants="" ;;
  live) variants="small" ;;
  small|turbo|large) variants=${1:-small} ;;
  all) variants="small turbo large" ;;
  *) echo "Usage: sh scripts/prepare-asr-mac.sh [engine|live-engine|live|small|turbo|turbo-fp16|medium-q5|large|all]" >&2; exit 2 ;;
esac
. scripts/fetch-verified.sh

commit=96ec4d9823e9d0211944172da35f9f29134af990
weights_url=https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1
runtime="$PWD/.local/runtime"
engine="$PWD/.local/engine/asr"
models="$PWD/.local/models/whisper"
if [ "$mode" = turbo-fp16 ]; then
    mkdir -p "$models"
    fetch_verified "$models/ggml-large-v3-turbo.bin" 1fc70f774d38eb169993ac391eea357ef47c88757ef72ee5943879b7e8e2bc69 \
        "$weights_url/ggml-large-v3-turbo.bin"
    exit 0
fi
if [ "$mode" = medium-q5 ]; then
    mkdir -p "$models"
    fetch_verified "$models/ggml-medium-q5_0.bin" 19fea4b380c3a618ec4723c3eef2eb785ffba0d0538cf43f8f235e7b3b34220f \
        "$weights_url/ggml-medium-q5_0.bin"
    exit 0
fi
mkdir -p "$runtime" "$engine" "$models"
archive="$runtime/whisper-96ec4d98.tar.gz"
fetch_verified "$archive" 4d46e659151f31535b3947e322a58b0c604d3cbe93dfb284294e989a19d25ad7 \
    "https://codeload.github.com/ggml-org/whisper.cpp/tar.gz/$commit"
src="$runtime/whisper.cpp-$commit"
tar -xzf "$archive" -C "$runtime"
if command -v cmake >/dev/null; then
    cmake=cmake
else
    tools="$PWD/.local/whisper-build-tools"
    if [ ! -x "$tools/bin/cmake" ]; then
        python3 -m venv "$tools"
        "$tools/bin/python" -m pip install --only-binary=:all: cmake==3.31.6
    fi
    cmake="$tools/bin/cmake"
fi
if [ "$mode" = live-engine ] || [ "$mode" = live ]; then
    live="$runtime/whisper-product"
    "$cmake" -S native/whisper-live -B "$live" -DWHISPER_SOURCE="$src" \
        -DCMAKE_BUILD_TYPE=Release -DBUILD_SHARED_LIBS=OFF -DWHISPER_BUILD_EXAMPLES=OFF \
        -DWHISPER_BUILD_TESTS=OFF -DWHISPER_BUILD_SERVER=OFF -DGGML_METAL_EMBED_LIBRARY=ON -DGGML_NATIVE=OFF
    "$cmake" --build "$live" --target whisper-live --parallel 4
    # The pinned Whisper source archive carries the byte-identical MIT Silero
    # VAD artifact published by ggml-org/whisper-vad at 9ffd54a.
    vad="$src/models/for-tests-silero-v6.2.0-ggml.bin"
    [ "$(shasum -a 256 "$vad" | cut -d' ' -f1)" = 2aa269b785eeb53a82983a20501ddf7c1d9c48e33ab63a41391ac6c9f7fb6987 ] ||
        { echo "Silero VAD SHA-256 mismatch." >&2; exit 1; }
    install -m 644 "$vad" "$engine/ggml-silero-v6.2.0.bin"
    install -m 644 native/licenses/silero-vad-LICENSE "$engine/silero-vad-LICENSE"
    install -m 755 "$live/whisper-live" "$engine/whisper-live"
else
    "$cmake" -S "$src" -B "$runtime/whisper-build" -DCMAKE_BUILD_TYPE=Release -DBUILD_SHARED_LIBS=OFF \
        -DWHISPER_BUILD_TESTS=OFF -DWHISPER_BUILD_SERVER=OFF -DGGML_METAL_EMBED_LIBRARY=ON -DGGML_NATIVE=OFF
    "$cmake" --build "$runtime/whisper-build" --target whisper-cli --parallel 6
    install -m 755 "$runtime/whisper-build/bin/whisper-cli" "$engine/whisper-cli"
fi
install -m 644 "$src/LICENSE" "$engine/LICENSE"

for variant in $variants; do
    case "$variant" in
        small) file=ggml-small-q5_1.bin; hash=ae85e4a935d7a567bd102fe55afc16bb595bdb618e11b2fc7591bc08120411bb ;;
        turbo) file=ggml-large-v3-turbo-q5_0.bin; hash=394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2 ;;
        large) file=ggml-large-v3-q5_0.bin; hash=d75795ecff3f83b5faa89d1900604ad8c780abd5739fae406de19f23ecd98ad1 ;;
    esac
    cached="$PWD/.local/asr/whisper.cpp/$file"
    if [ ! -e "$models/$file" ] && [ -f "$cached" ] && [ "$(shasum -a 256 "$cached" | cut -d' ' -f1)" = "$hash" ]; then
        ln "$cached" "$models/$file" || cp "$cached" "$models/$file"
    fi
    fetch_verified "$models/$file" "$hash" "$weights_url/$file"
done
