#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
. scripts/fetch-verified.sh
pack="$PWD/.local/models/diarization"
cache="$PWD/.local/runtime"
mkdir -p "$pack" "$cache"
archive="$cache/pyannote-segmentation-3-0.tar.bz2"
base=https://github.com/k2-fsa/sherpa-onnx/releases/download
seg=sherpa-onnx-pyannote-segmentation-3-0
emb=3dspeaker_speech_campplus_sv_zh_en_16k-common_advanced.onnx
fetch_verified "$archive" 24615ee884c897d9d2ba09bb4d30da6bb1b15e685065962db5b02e76e4996488 \
  "$base/speaker-segmentation-models/$seg.tar.bz2"
staged=$(mktemp -d "$pack/.prepare.XXXXXX")
trap 'rm -rf "$staged"' EXIT
tar -xjf "$archive" -C "$staged" "$seg/model.onnx" "$seg/LICENSE"
mv "$staged/$seg/LICENSE" "$pack/segmentation-LICENSE"
mv "$staged/$seg/model.onnx" "$pack/segmentation.onnx"
fetch_verified "$pack/embedding.onnx" 53cab20ba8f2eb2f6e2d89ecc18e88ef3222169b61b4419cbc13666744a4574b \
  "$base/speaker-recongition-models/$emb"
cp native/licenses/sherpa-onnx-LICENSE "$pack/embedding-LICENSE"
cp scripts/diarization-models.txt "$pack/NOTICE.txt"
