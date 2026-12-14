import { useState, type FormEvent } from "react";
import { invoke } from "@tauri-apps/api/core";

type Features = {
  text_translation: boolean;
  selection_translation: boolean;
  rest_translation: boolean;
  live_transcription: boolean;
  live_translation: boolean;
};

export type OpenAiStatus = {
  key_saved: boolean;
  settings: Features & { text_model: string };
};

const features: { id: keyof Features; label: string; data: string }[] = [
  { id: "text_translation", label: "텍스트 번역", data: "입력한 텍스트" },
  { id: "selection_translation", label: "드래그 번역", data: "선택한 텍스트" },
  { id: "rest_translation", label: "REST 번역", data: "클라이언트가 요청한 텍스트" },
  { id: "live_transcription", label: "실시간 전사", data: "마이크 또는 시스템 오디오" },
  { id: "live_translation", label: "실시간 자막 번역", data: "전사문 또는 OpenAI 전사와 함께 선택한 오디오" },
];

export function OpenAiSettings({
  onChange, onPending, disabled,
}: {
  onChange: (settings: OpenAiStatus["settings"]) => void;
  onPending: (pending: boolean) => void;
  disabled: boolean;
}) {
  const [status, setStatus] = useState<OpenAiStatus | null>(null);
  const [key, setKey] = useState("");
  const [draft, setDraft] = useState<OpenAiStatus["settings"] | null>(null);
  const [pending, setPending] = useState(false);
  const [notice, setNotice] = useState("");
  const [error, setError] = useState("");
  async function update(command: string, args: Record<string, unknown>, success: string) {
    const changesRoute = command !== "openai_status";
    if (changesRoute) onPending(true);
    setPending(true);
    setError("");
    setNotice("");
    try {
      const next = await invoke<OpenAiStatus>(command, args);
      setStatus(next);
      setDraft(next.settings);
      onChange(next.settings);
      if (command === "openai_set_key") setKey("");
      setNotice(success);
    } catch (e) {
      setError(String(e));
      if (changesRoute) {
        const settings = await invoke<OpenAiStatus["settings"]>("openai_preferences").catch(() => null);
        if (settings) {
          setDraft(settings);
          onChange(settings);
        }
      }
    } finally {
      setPending(false);
      if (changesRoute) onPending(false);
    }
  }

  function saveKey(event: FormEvent) {
    event.preventDefault();
    if (key.trim()) void update("openai_set_key", { key: key.trim() }, "API 키를 저장했습니다.");
  }

  function saveSettings(event: FormEvent) {
    event.preventDefault();
    if (draft) void update("openai_save_settings", { settings: draft }, "OpenAI 설정을 저장했습니다.");
  }

  return <details className="openai-settings" onToggle={(event) => {
    if (event.currentTarget.open && !status && !pending) void update("openai_status", {}, "");
  }}>
    <summary>OpenAI API</summary>
    <form onSubmit={saveKey}>
      <label>API 키
        <input type="password" aria-label="OpenAI API 키" autoComplete="off" spellCheck={false}
          placeholder={status?.key_saved ? "키 저장됨" : "OpenAI API 키"}
          value={key} disabled={pending || disabled} onChange={(e) => setKey(e.target.value)} />
      </label>
      <div className="openai-actions">
        <button className="minor" disabled={!key.trim() || pending || disabled}>키 저장</button>
        {status?.key_saved && <button type="button" className="minor" disabled={pending || disabled}
          onClick={() => void update("openai_set_key", { key: null }, "API 키를 삭제하고 로컬 처리로 전환했습니다.")}>
          키 삭제
        </button>}
      </div>
    </form>
    {draft && <form onSubmit={saveSettings}>
      <fieldset disabled={pending || disabled || !status?.key_saved}>
        <legend>OpenAI를 사용할 기능</legend>
        {features.map(({ id, label, data }) => <label className="openai-feature" key={id}>
          <input type="checkbox" checked={draft[id]}
            onChange={(e) => setDraft({ ...draft, [id]: e.target.checked })} />
          <span>{label}<small>{data}</small></span>
        </label>)}
        <label>OpenAI 번역 모델
          <input value={draft.text_model} onChange={(e) => setDraft({ ...draft, text_model: e.target.value })} />
        </label>
        <button className="minor">기능 설정 저장</button>
      </fieldset>
    </form>}
    {notice && <p role="status">{notice}</p>}
    {error && <p className="error" role="alert">{error}</p>}
  </details>;
}
