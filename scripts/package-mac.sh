#!/bin/sh
set -eu
cd "$(dirname "$0")/.."

if [ "$(uname -s)-$(uname -m)" != Darwin-arm64 ]; then
    echo "Apple Silicon Mac에서 실행해 주세요." >&2
    exit 1
fi

# The normal preset is available before the first download.
fp16=.local/models/whisper/ggml-large-v3-turbo.bin
expected_fp16=1fc70f774d38eb169993ac391eea357ef47c88757ef72ee5943879b7e8e2bc69
if [ ! -f "$fp16" ] || ! printf '%s  %s\n' "$expected_fp16" "$fp16" | shasum -a 256 -c -; then
    echo "Turbo FP16을 준비하세요. sh scripts/prepare-asr-mac.sh turbo-fp16" >&2
    exit 1
fi
qwen=.local/models/Qwen3.5-2B-Q4_K_M.gguf
expected_qwen=aaf42c8b7c3cab2bf3d69c355048d4a0ee9973d48f16c731c0520ee914699223
if [ ! -f "$qwen" ] || ! printf '%s  %s\n' "$expected_qwen" "$qwen" | shasum -a 256 -c -; then
    echo "Qwen 2B를 준비하세요. sh scripts/prepare-mac.sh 2B" >&2
    exit 1
fi
npm run build
# Match the minimum macOS of the bundled Whisper worker in this trial distribution.
mkdir -p .local/packages .local/mac-staging.noindex
package_dir=$(mktemp -d .local/packages/malimana.XXXXXX)
contents=$(mktemp -d .local/mac-staging.noindex/package.XXXXXX)
cleanup() {
    rm -rf "$contents"
    rm -f "$package_dir/download.pending" "$package_dir/image.pending.dmg"
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM
python3 scripts/mac-bundle.py stage "$contents" \
    --config '{"bundle":{"macOS":{"minimumSystemVersion":"26.0"}}}'
bundle="$contents/malimana.app"
plist="$bundle/Contents/Info.plist"
version=$(/usr/libexec/PlistBuddy -c 'Print CFBundleShortVersionString' "$plist")
identifier=$(/usr/libexec/PlistBuddy -c 'Print CFBundleIdentifier' "$plist")
if [ "$(plutil -extract LSMinimumSystemVersion raw "$plist")" != 26.0 ]; then
    echo "시험판의 최소 macOS 버전을 확인해 주세요." >&2
    exit 1
fi
if [ "$identifier" != app.malimana.desktop ]; then
    echo "배포 번들의 앱 ID가 올바르지 않습니다." >&2
    exit 1
fi
case "$version" in
    ''|*[!0-9A-Za-z.+-]*) echo "앱 버전을 확인해 주세요." >&2; exit 1 ;;
esac

bundled_models="$bundle/Contents/Resources/models/whisper"
mkdir -p "$bundled_models"
install -m 0644 "$fp16" "$bundled_models/ggml-large-v3-turbo.bin"
printf '%s  %s\n' "$expected_fp16" "$bundled_models/ggml-large-v3-turbo.bin" | shasum -a 256 -c -
install -m 0644 native/licenses/openai-whisper-LICENSE "$bundled_models/LICENSE"
bundled_qwen="$bundle/Contents/Resources/models/Qwen3.5-2B-Q4_K_M.gguf"
install -m 0644 "$qwen" "$bundled_qwen"
printf '%s  %s\n' "$expected_qwen" "$bundled_qwen" | shasum -a 256 -c -
install -m 0644 native/licenses/qwen-3.5-LICENSE "$bundle/Contents/Resources/models/Qwen-LICENSE"
install -m 0644 native/licenses/qwen-3.5-NOTICE "$bundle/Contents/Resources/models/Qwen-NOTICE"


codesign --force --sign "${MALIMANA_PACKAGE_SIGNING_IDENTITY:--}" "$contents/malimana.app"
codesign --verify --deep --strict "$contents/malimana.app"
cp docs/macos-quick-start.txt "$contents/빠른 시작.txt"

# Include only the reviewed optional Skill files. Never copy a user's skills.
skill_path="Codex Skills/malimana"
mkdir -p "$contents/$skill_path/agents" "$contents/$skill_path/scripts"
cp skills/malimana/scripts/transcribe.py "$contents/$skill_path/scripts/"
cp skills/malimana/SKILL.md "$contents/$skill_path/"
cp skills/malimana/agents/openai.yaml "$contents/$skill_path/agents/"

archive="$package_dir/malimana-$version-macos-arm64.zip"
# Mark the Korean guide as UTF-8 even for readers that default to a legacy ZIP encoding.
# Keep the signed bundle's executable modes and omit host-specific AppleDouble entries.
LC_ALL=en_US.UTF-8 COPYFILE_DISABLE=1 /usr/bin/tar --format zip -cf "$package_dir/download.pending" \
    -C "$contents" malimana.app "빠른 시작.txt" "$skill_path"
unzip -tq "$package_dir/download.pending" >/dev/null
unzip -p "$package_dir/download.pending" "빠른 시작.txt" | cmp - docs/macos-quick-start.txt
for file in SKILL.md agents/openai.yaml scripts/transcribe.py; do
    unzip -p "$package_dir/download.pending" "$skill_path/$file" | cmp - "skills/malimana/$file"
done
mv "$package_dir/download.pending" "$archive"
# Both formats contain the same signed app. Only the disk image has the install shortcut.
ln -s /Applications "$contents/Applications"
image="$package_dir/malimana-$version-macos-arm64.dmg"
hdiutil create -quiet -fs HFS+ -format UDZO -volname "Malimana $version" -srcfolder "$contents" "$package_dir/image.pending.dmg"
hdiutil verify -quiet "$package_dir/image.pending.dmg"
mv "$package_dir/image.pending.dmg" "$image"
(
    cd "$package_dir"
    for file in *.zip *.dmg; do
        shasum -a 256 "$file" > "$file.sha256"
    done
)
echo "$(pwd)/$image"
echo "$(pwd)/$archive"
