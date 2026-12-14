#!/bin/sh
set -eu
cd "$(dirname "$0")/.."

sdk_version=$(xcrun --sdk macosx --show-sdk-version)
if [ "${sdk_version%%.*}" -lt 26 ]; then
    echo "Apple SpeechTranscriber 빌드에는 macOS 26 SDK가 필요합니다."
    exit 0
fi

engine=.local/engine/asr
mkdir -p "$engine"
candidate=$(mktemp "$engine/.apple-speech-live.XXXXXX")
trap 'rm -f "$candidate"' EXIT
xcrun --sdk macosx swiftc -parse-as-library -O -target "$(uname -m)-apple-macos13.0" \
    native/apple-speech-live.swift -o "$candidate"
chmod 755 "$candidate"
mv "$candidate" "$engine/apple-speech-live"
