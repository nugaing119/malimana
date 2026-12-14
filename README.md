# Malimana

Apple Silicon Mac용 실시간 자막과 회의 기록 앱입니다. 마이크와 시스템 소리에서 한국어 자막을 만들고, 영어 → 한국어와 한국어 → 영어를 기기에서 번역합니다.

- 실시간 자막을 중지한 뒤 보관함에 저장하거나 **다음 자막 준비**로 새 세션을 준비할 수 있습니다.
- 녹음을 켠 세션은 M4A를 지정한 폴더에 저장합니다.
- 저장한 기록을 검수한 뒤 로컬 MCP로 공유하고 `$malimana`를 사용해 회의록·교육 노트·강연 노트 초안을 받을 수 있습니다.

## macOS 빌드와 패키지 만들기

Apple Silicon과 macOS 26 이상이 필요합니다. Xcode Command Line Tools, macOS 26 이상 SDK, Rust/Cargo, Node.js와 npm, Python 3를 준비합니다.

아래 명령으로 의존성, 실행기와 모델을 준비하고 0.1.51의 ZIP과 DMG를 만듭니다. 처음 준비할 때 인터넷 연결이 필요합니다.

```sh
npx --yes pnpm@10.32.1 install --frozen-lockfile
sh scripts/prepare-mac.sh 2B
sh scripts/prepare-asr-mac.sh live-engine
sh scripts/prepare-asr-mac.sh turbo-fp16
sh scripts/prepare-apple-speech-mac.sh
sh scripts/prepare-cohere-asr-mac.sh engine
sh scripts/package-mac.sh
```

설치 파일은 `.local/packages/`에 생성됩니다. ZIP과 DMG에 Whisper Turbo FP16과 Qwen 3.5 2B가 포함되므로, 기본 자막 세 방향은 설치 후 오프라인으로 실행할 수 있습니다. 첫 사용 시 선택한 소리 입력에 macOS 권한이 필요합니다. 스크립트는 시험용 임시 서명을 적용합니다.

- [설치와 첫 자막 저장](docs/macos-quick-start.txt)
- [백업과 복원](docs/backup-restore.txt)
- [Codex 연결과 초안 검수](docs/agent-captions.md)

## 테스트

```sh
npm run build
node --test tests/caption-citation/*.test.mjs
python3 -m unittest discover -s tests
cargo test --locked --manifest-path src-tauri/Cargo.toml
```

번들 리소스를 사용하는 Rust 테스트는 위의 실행기 준비 단계를 먼저 수행합니다.

## 라이선스

Malimana 소스는 [MIT 라이선스](LICENSE)를 따릅니다. 외부 구성요소와 모델의 라이선스 및 표시 사항은 [native/licenses](native/licenses)에 있습니다.
