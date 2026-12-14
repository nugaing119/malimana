#!/bin/sh
set -eu
cd "$(dirname "$0")/.."

signing_identity=${MALIMANA_SIGNING_IDENTITY:-}
local_identity=.local/macos-signing/identity
if [ -z "$signing_identity" ] && [ -f "$local_identity" ]; then
    if ! IFS= read -r signing_identity < "$local_identity" || [ -z "$signing_identity" ]; then
        echo "로컬 코드 서명 인증서 지문을 읽을 수 없습니다: $local_identity" >&2
        exit 1
    fi
fi

sh scripts/prepare-mac.sh
sh scripts/prepare-asr-mac.sh live
sh scripts/prepare-apple-speech-mac.sh
sh scripts/prepare-cohere-asr-mac.sh engine
npx --yes pnpm@10.32.1 install --frozen-lockfile
npm run build
mkdir -p .local/mac-staging.noindex
stage=$(mktemp -d .local/mac-staging.noindex/install.XXXXXX)
cleanup() {
    rm -rf "$stage"
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM
python3 scripts/mac-bundle.py stage "$stage"
bundle="$stage/malimana.app"
# Reuse the configured identity so macOS can recognize the app after a rebuild.
codesign --force --sign "${signing_identity:--}" "$bundle"
codesign --verify --deep --strict "$bundle"
# Swap complete bundles even if another build installed one while this bundle was staged.
python3 - "$stage/malimana.app" .local/malimana.app <<'PY'
import ctypes
import errno
import os
import sys

source, destination = sys.argv[1:]
try:
    os.rename(source, destination)
except OSError as error:
    if error.errno not in (errno.EEXIST, errno.ENOTEMPTY):
        raise
    swap = ctypes.CDLL(None, use_errno=True).renamex_np
    swap.argtypes = (ctypes.c_char_p, ctypes.c_char_p, ctypes.c_uint)
    swap.restype = ctypes.c_int
    rename_swap = 0x00000002
    if swap(os.fsencode(source), os.fsencode(destination), rename_swap) != 0:
        code = ctypes.get_errno()
        raise OSError(code, os.strerror(code), destination)
PY
if ! codesign --verify --deep --strict .local/malimana.app; then
    trap - EXIT
    echo "설치된 앱을 검증하지 못했습니다. 교체 작업 폴더: $stage" >&2
    exit 1
fi
echo "앱 실행: open .local/malimana.app"
