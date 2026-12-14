import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import { PrivacySettingsButton, SetupNotice, type LocalModelStatus } from "./SetupNotice";

type SelectionStatus = {
  supported: boolean;
  enabled: boolean;
  trusted: boolean;
  monitoring: boolean;
};

export function SelectionTranslationSettings({ openai = false, localModelStatus, onOpenModels }: {
  openai?: boolean;
  localModelStatus: LocalModelStatus;
  onOpenModels: () => void;
}) {
  const [status, setStatus] = useState<SelectionStatus | null>(null);
  const [changing, setChanging] = useState(false);
  const [readError, setReadError] = useState("");
  const [error, setError] = useState("");

  useEffect(() => {
    const refresh = () => {
      invoke<SelectionStatus>("selection_status").then(next => {
        setStatus(next);
        setReadError("");
      }).catch((failure) => setReadError(String(failure)));
    };
    refresh();
    window.addEventListener("focus", refresh);
    return () => window.removeEventListener("focus", refresh);
  }, []);

  async function change() {
    if (!status || changing) return;
    const enabled = !status.enabled;
    setChanging(true);
    setError("");
    try {
      setStatus(await invoke<SelectionStatus>("set_selection_translation", { enabled }));
    } catch (failure) {
      setError(String(failure));
      invoke<SelectionStatus>("selection_status").then(setStatus).catch(() => {});
    } finally {
      setChanging(false);
    }
  }

  if (!status && !readError) return <p role="status">드래그 번역 상태를 확인하는 중…</p>;
  if (status && !status.supported && !error) return <p>이 환경에서는 드래그 번역을 사용할 수 없습니다.</p>;

  return (
    <div className="selection-settings">
      <div className="settingsHead">
        <div>
          <p>영어는 선택하면 바로 한국어로 번역합니다. 한글은 원문을 복사하거나 영어로 번역할 수 있습니다.</p>
          {openai && <p>번역할 때 선택한 텍스트를 OpenAI로 전송합니다.</p>}
        </div>
        {status?.supported && (
          <button className="minor" disabled={changing} aria-pressed={status.enabled}
            aria-label={status.enabled ? "드래그 즉시 번역 끄기" : "드래그 즉시 번역 켜기"}
            onClick={() => void change()}>
            {status.enabled ? "끄기" : "켜기"}
          </button>
        )}
      </div>
      {status?.enabled && !status.trusted && (
        <SetupNotice message="손쉬운 사용에서 Malimana를 허용하면 드래그로 선택한 문장을 읽을 수 있습니다.">
          <PrivacySettingsButton pane="accessibility" label="손쉬운 사용 설정 열기" />
        </SetupNotice>
      )}
      {status?.supported && !openai && localModelStatus !== "checking" && localModelStatus !== "ready" && (
        <SetupNotice message={localModelStatus === "runtime_missing" ? "드래그한 문장을 번역하려면 로컬 번역 실행기를 준비해 주세요."
          : "드래그한 문장을 번역하려면 앱 공통 번역 모델을 선택해 주세요."}>
          <button className="minor" onClick={onOpenModels}>번역 모델 설정</button>
        </SetupNotice>
      )}
      {status?.enabled && status.trusted && !status.monitoring && !error &&
        <p role="status">선택 감지를 시작하지 못했습니다. 기능을 껐다가 다시 켜 주세요.</p>}
      {error && <p className="error" role="alert">{error}</p>}
      {readError && <p className="error" role="alert">{readError}</p>}
    </div>
  );
}
