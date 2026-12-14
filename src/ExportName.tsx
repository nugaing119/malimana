import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import type { LibrarySelection } from "./library";
import type { AudioInput } from "./LiveCaptionHistory";
import "./export-name.css";

type Content = {
  original: boolean; translation: boolean; minutes: number | null;
  correction?: number; refinement?: number; input: AudioInput | null;
};
type Suggestion = { key: string; name: string; error?: string; edited?: string };

function invalidName(name: string) {
  if (!name || name.startsWith(".") || name.endsWith(".")) return "파일 이름을 입력하고 앞뒤의 점을 지워 주세요.";
  if (/[<>:"/\\|?*\u0000-\u001f\u007f-\u009f\u2028-\u202e\u2066-\u2069\ufeff]/u.test(name))
    return "폴더 경로나 특수문자를 뺀 이름을 입력하세요.";
  if (/^(?:CON|PRN|AUX|NUL|COM[1-9]|LPT[1-9])\s*(?:\.|$)/i.test(name)) return "다른 파일 이름을 입력하세요.";
  if (new TextEncoder().encode(name).length > 200) return "파일 이름을 200바이트 이내로 줄여 주세요.";
  return "";
}

export function useExportName({ number, revision }: LibrarySelection, options: Content, enabled: boolean) {
  // Changing just the format keeps a manual edit. Changing the version or scope
  // requests a fresh name. Don't accept a stale response from the previous item.
  const key = enabled ? JSON.stringify({number, revision, options}) : "";
  const [state, set] = useState<Suggestion>();
  useEffect(() => {
    set(undefined);
    if (!key) return;
    let current = true;
    void invoke<string>("suggest_export_name", JSON.parse(key)).then(name => {
      if (current) set({ key, name });
    }).catch(e => {
      if (current) set({ key, name:"", error:String(e) });
    });
    return () => { current = false; };
  }, [key]);
  const ready = state?.key === key ? state : undefined;
  const value = ready?.edited ?? ready?.name ?? "";
  const stem = value.trim().normalize("NFC");
  const error = ready ? ready.error ?? invalidName(stem) : "";
  return {
    value, stem, error, valid: !!ready && !error, loading: !ready,
    editable: !!ready && !ready.error, changed: ready?.edited !== undefined,
    change: (edited?: string) => { if (ready) set({ ...ready, edited }); },
  };
}

export function ExportName({ field, format, resetMessage }: {
  field: ReturnType<typeof useExportName>; format: string; resetMessage: () => void;
}) {
  return <div className="export-name">
    <label>파일 이름
      <span className="export-name-row">
        <input aria-label="파일 이름" type="text" spellCheck={false} autoComplete="off"
          placeholder={field.loading ? "이름을 준비하는 중…" : "파일 이름"}
          value={field.value} disabled={!field.editable} aria-invalid={!!field.error}
          onChange={event => { field.change(event.target.value); resetMessage(); }} />
        <span>.{format}</span>
      </span>
    </label>
    {field.error && <p role="alert" className="error">{field.error}</p>}
    {field.changed && <button type="button" className="minor"
      onClick={() => {field.change(); resetMessage();}}>추천 이름 복원</button>}
    <p className="model">파일 저장을 누르면 폴더를 선택합니다. 같은 이름이 있으면 ‘_사본2’부터 붙입니다.</p>
  </div>;
}
