import { size, useStorage } from "./Installation";
import { PrivacySettingsButton } from "./SetupNotice";
import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import type { AppleStatus, LiveSetupStatus } from "./LiveSubtitles";
import { liveAsrModels } from "./asr-models";
import { InstallProgress } from "./ModelGuide";
import type { ModelInstall } from "./useModelInstall";
import "./caption-setup.css";

const dismissedKey = "malimana.caption-setup-dismissed";

export function shouldShowSetup() {
  try {
    return !localStorage.getItem(dismissedKey) && !localStorage.getItem("malimana.live-caption-options");
  } catch {
    return true;
  }
}

export function CaptionSetup({
  installer,
  onDismiss,
  onLive,
  onModels,
  cloud,
}: {
  installer: ModelInstall;
  onDismiss: () => void;
  onLive: () => void;
  onModels: () => void;
  cloud: boolean | null;
}) {
  const [setup, setSetup] = useState<LiveSetupStatus | null>(null);
  const [pack, setPack] = useState<AppleStatus | null>(null);
  const [failed, setFailed] = useState(false);
  const [attempt, setAttempt] = useState(0);
  const [permissions, setPermissions] = useState<{ microphone: string; system: boolean }>();
  const [permissionError, setPermissionError] = useState(false);
  const { data: storage, error: diskError } = useStorage(attempt);
  const localTranslation = installer.models?.find(item => item.model === "qwen_2b");
  const localTranslationReady = localTranslation?.installed === true && localTranslation.runtimeReady;
  const installed = installer.job?.phase === "installed" ? installer.job.model : undefined;
  useEffect(() => {
    let current = true;
    const refresh = () => setAttempt((value) => value + 1);
    setFailed(false);
    void invoke<LiveSetupStatus>("live_setup_status")
      .then((status) => {
        if (current) setSetup(status);
      })
      .catch(() => {
        if (current) setFailed(true);
      });
    window.addEventListener("focus", refresh);
    return () => {
      current = false;
      window.removeEventListener("focus", refresh);
    };
  }, [attempt, installed, installer.changing]);

  useEffect(() => {
    let current = true;
    setPack(null);
    setPermissionError(false);
    void invoke<{ microphone: string; system: boolean }>("caption_permissions")
      .then((result) => {
        if (current) setPermissions(result);
      })
      .catch(() => {
        if (current) {
          setPermissions(undefined);
          setPermissionError(true);
        }
      });
    if (!localTranslationReady) void invoke<AppleStatus>("apple_speech_status", { direction: "ko-en", translationOnly: true })
      .catch(() => "unavailable" as const)
      .then((status) => {
        if (current) setPack(status);
      });
    return () => {
      current = false;
    };
  }, [attempt, localTranslationReady]);

  function dismiss() {
    try {
      localStorage.setItem(dismissedKey, "1");
    } catch {
      /* Only this launch. */
    }
    onDismiss();
  }

  const device = setup?.device;
  const description = [
    device?.chip,
    device?.memoryGb && device.memoryGb + " GB",
    device?.osVersion && "macOS " + device.osVersion,
  ]
    .filter(Boolean)
    .join(" · ");
  const supported = setup?.supported && (!device?.osVersion || parseInt(device.osVersion, 10) >= 26);
  const model = setup && liveAsrModels[setup.recommendedEngine];
  const useQ5 = setup?.recommendedEngine === "whisper_turbo_q5";
  const ready = useQ5 ? setup.whisperTurboQ5 : setup?.whisperTurboFp16;
  const canUseInstalled =
    setup?.whisperRuntime && (setup.whisperTurboFp16 || setup.whisperTurboQ5 || setup.whisperSmall);
  const required = useQ5 ? storage?.q5Bytes : storage?.fp16Bytes;
  const insufficient = required !== undefined && storage?.freeBytes != null && storage.freeBytes < required;
  const showInstall = !ready && setup?.whisperRuntime && !installer.active;
  return (
    <section className="caption-setup" aria-labelledby="setup-title">
      <div className="heading">
        <h1 id="setup-title" tabIndex={-1}>
          실시간 자막 준비
        </h1>
        <div className="install-row">
          <button className="minor" onClick={() => setAttempt((n) => n + 1)}>
            다시 확인
          </button>
          <button className="minor" onClick={dismiss}>
            나중에 설정
          </button>
        </div>
      </div>
      {storage?.fromImage && (
        <p className="setup-alert" role="alert">
          설치 디스크에서 실행 중입니다. 앱을 종료하고 malimana.app을 응용 프로그램으로 복사한 뒤 다시 여세요.
        </p>
      )}
      <div className="setup-device">
        <img src="/brand/mascot/listening.png" alt="" width="80" height="80" />
        <div>
          <strong>
            {description || (setup || failed ? "이 Mac의 사양을 확인할 수 없습니다" : "Mac 사양 확인 중…")}
          </strong>
          <p>
            {!setup
              ? "Apple Silicon Mac · macOS 26 이상"
              : !device?.memoryGb
                ? "메모리가 8 GB라면 모델 직접 선택에서 Turbo Q5를 설치하세요."
                : useQ5
                  ? "메모리를 적게 사용하는 Turbo Q5를 추천합니다."
                  : "한국어 음성 인식에는 Turbo FP16을 추천합니다."}
          </p>
          <p className="setup-space">
            {storage
              ? "저장 공간 " + size(storage.freeBytes) + (storage.freeBytes != null ? " 사용 가능" : "")
              : diskError || "저장 공간 확인 중…"}
          </p>
        </div>
      </div>
      {failed ? (
        <p role="alert">
          준비 상태를 확인하지 못했습니다.{" "}
          <button className="minor" onClick={() => setAttempt((n) => n + 1)}>
            다시 확인
          </button>
        </p>
      ) : setup && !supported ? (
        <p role="alert">실시간 자막에는 Apple Silicon Mac과 macOS 26 이상이 필요합니다.</p>
      ) : (
        setup &&
        model && (
          <>
            <ol className="setup-steps">
              <li>
                <div>
                  <strong>음성 인식 모델</strong>
                  <p>
                    {model.name} · {required ? size(required) : model.disk}
                    {!setup.whisperRuntime ? " · 실행기를 찾을 수 없습니다." : ready ? " · 설치됨" : ""}
                  </p>
                  {!ready && insufficient && (
                    <p className="error" role="alert">
                      설치 공간 부족 · 모델 안내에서 공간을 확보하거나 더 작은 모델을 선택하세요.
                    </p>
                  )}
                  {!ready && canUseInstalled && (
                    <p>설치된 {liveAsrModels[setup.automaticEngine].name}으로도 시작할 수 있습니다.</p>
                  )}
                  {(installer.active || installer.error || (installer.job?.model === model.id && !ready)) && (
                    <InstallProgress installer={installer} />
                  )}
                </div>
                {showInstall && (
                  <button
                    className={canUseInstalled ? "minor" : "primary"}
                    disabled={installer.changing || insufficient}
                    onClick={() => void installer.install(setup.recommendedEngine)}
                  >
                    {useQ5 ? "Q5 설치" : "FP16 설치"}
                  </button>
                )}
              </li>
              <li>
                <div>
                  <strong>영어 · 한국어 번역</strong>
                  {localTranslationReady && (
                    <p>영어 → 한국어와 한국어 → 영어 · 로컬 번역 준비 완료</p>
                  )}
                  <p>한국어 회의는 번역 팩 없이 기록할 수 있습니다.</p>
                  {!localTranslationReady && <p role="status">
                    {!pack
                      ? "한국어와 영어 번역 팩 확인 중…"
                      : pack === "ready"
                        ? "Apple 기기 내 번역 · 준비 완료"
                        : pack === "translation_missing"
                          ? "Apple 번역을 선택할 때는 시스템 설정의 번역 언어에서 한국어·영어 팩을 받으세요."
                          : "번역 상태를 확인할 수 없습니다. 언어 팩을 확인하거나 자막 옵션에서 다른 번역 방식을 선택하세요."}
                  </p>}
                </div>
              </li>
              <li>
                <div>
                  <strong>소리 입력과 권한</strong>
                  <p>
                    시스템 소리 ·{" "}
                    {permissions?.system
                      ? "화면 녹음 권한 확인됨"
                      : permissionError
                        ? "확인 불가"
                        : permissions
                          ? "첫 시작 때 권한 확인"
                          : "확인 중…"}
                  </p>
                  <p>
                    마이크 ·{" "}
                    {permissions?.microphone === "allowed"
                      ? "허용됨"
                      : permissions?.microphone === "blocked"
                        ? "차단됨"
                        : permissionError
                          ? "확인 불가"
                          : "마이크를 선택한 경우에만 요청"}
                  </p>
                  <p>필요한 권한을 허용한 뒤 앱을 다시 여세요. 이 화면에서는 소리를 수집하지 않습니다.</p>
                </div>
                <div className="setup-permissions">
                  {permissions && !permissions.system && (
                    <PrivacySettingsButton pane="system" label="시스템 오디오 설정" />
                  )}
                  {permissions?.microphone === "blocked" && (
                    <PrivacySettingsButton pane="microphone" label="마이크 설정" />
                  )}
                </div>
              </li>
              <li>
                <div>
                  <strong>첫 자막과 보관함 저장</strong>
                  <p>
                    ‘시스템 소리만’과 ‘한국어 → 한국어’ 선택 → 자막 시작 → 다른 앱에서 한국어 음성 재생 → 원문 확인 → 중지 → 보관함에 저장
                  </p>
                </div>
              </li>
            </ol>
            <p className="setup-state">
              <strong>{canUseInstalled ? (localTranslationReady ? "기본 모델 준비 완료" : "한국어 음성 인식 모델 준비 완료") : "기본 설정 확인"}</strong> ·{" "}
              {cloud === null
                ? "처리 위치 확인 중"
                : cloud
                  ? "OpenAI 설정이 켜져 있습니다. 자막 시작 전 전사·번역 설정을 확인하세요."
                  : "이 Mac에서 전사·번역합니다. 기본 자막에는 API 키나 Qwen이 필요 없습니다."}
            </p>
            <div className="setup-actions">
              <button className="minor" onClick={onModels}>
                모델 직접 선택
              </button>
              <button
                className={canUseInstalled ? "primary" : "minor"}
                onClick={() => {
                  dismiss();
                  onLive();
                }}
              >
                실시간 자막 열기
              </button>
            </div>
          </>
        )
      )}
    </section>
  );
}
