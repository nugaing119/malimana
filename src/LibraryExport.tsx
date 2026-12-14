import { invoke } from "@tauri-apps/api/core";
import { useRef, useState } from "react";
import { createPortal } from "react-dom";
import { ExportName, useExportName } from "./ExportName";
import { LibraryDialog } from "./LibraryTools";
import type { LibraryDetails } from "./library";
import { inputLabel, type AudioInput } from "./LiveCaptionHistory";

type Props = { item: LibraryDetails; disabled: boolean; input: AudioInput | null; count: number };

export function LibraryExport({ item, disabled, input, count }: Props) {
  const [format, setFormat] = useState("txt");
  const [open, show] = useState(false);
  const [saving, setSaving] = useState(false);
  const [message, setMessage] = useState("");
  const [error, fail] = useState("");
  const inProgress = useRef(false);
  const scope = (input ? inputLabel[input] : "전체") + " " + count.toLocaleString() + "줄";
  const translated = open && item.session.captions.some(row => (!input || row.input === input) && row.translation?.trim());
  const file = useExportName(item, {
    original: true, translation: translated, minutes: null, input,
  }, open);
  async function save() {
    if (inProgress.current || disabled || !file.valid || !count) return;
    inProgress.current = true;
    setSaving(true);
    fail("");
    try {
      const saved = await invoke<string | null>("export_library_captions", {
        number: item.number, revision: item.revision, format, input, fileStem: file.stem,
      });
      if (saved) {
        setMessage(scope + " 저장 완료 · " + saved);
        show(false);
      }
    } catch (error) {
      fail("자막을 내보내지 못했습니다. " + String(error));
    } finally {
      inProgress.current = false;
      setSaving(false);
    }
  }
  return <div className="library-export">
    <div className="library-export-controls">
      <select value={format} aria-label="내보내기 파일 형식" disabled={disabled || saving}
        onChange={event => { setFormat(event.target.value); setMessage(""); }}>
        <option value="txt">.txt</option><option value="json">.json</option>
      </select>
      <button className="minor" disabled={disabled || saving || !count}
        onClick={() => {setMessage(""); fail(""); show(true);}}>내보내기</button>
    </div>
    <span role="status" className="model export-result">{message}</span>
    {open && createPortal(
      <LibraryDialog title="자막 내보내기" close={() => { if (!saving) show(false); }}>
        <p>{scope} · 자막 버전 {item.revision}</p>
        <fieldset disabled={saving}>
          <ExportName field={file} format={format} resetMessage={() => fail("")} />
        </fieldset>
        {error && <p role="alert" className="error">{error}</p>}
        <footer><button className="primary" disabled={disabled || saving || !file.valid || !count}
          onClick={() => void save()}>파일 저장</button></footer>
      </LibraryDialog>, document.body)}
  </div>;
}
