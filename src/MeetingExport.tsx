import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import { sourceLabel, type AudioInput } from "./LiveCaptionHistory";
import { ExportName, useExportName } from "./ExportName";
import { LibraryDialog } from "./LibraryTools";
import { captionSource, type LibrarySelection } from "./library";

const formats = {
  docx: "Word (.docx)",
  pdf: "PDF",
  md: "Markdown",
  txt: "텍스트 (.txt)",
  json: "JSON",
  notion: "Notion용 Markdown 복사",
};
type Options = LibrarySelection & {
  input: AudioInput | null;
  copies: number[];
  correction: number;
  versions: {edition:number;label:string}[];
  selected?: number;
  blocked: boolean;
  bilingual: boolean;
};

export default function MeetingExport({onOpenHandled, ...props}: Options & { onOpenHandled?: () => void }) {
  const [open, setOpen] = useState(false);
  useEffect(() => {
    if (onOpenHandled) {
      setOpen(true);
      onOpenHandled();
    }
  }, [onOpenHandled]);
  return (
    <>
      <button className="minor" disabled={props.blocked} onClick={() => setOpen(true)}>
        문서 내보내기
      </button>
      {open && <ExportDialog {...props} close={() => setOpen(false)} />}
    </>
  );
}
function ExportDialog({
  number,
  revision,
  input,
  copies,
  correction,
  versions,
  selected,
  bilingual,
  blocked,
  close,
}: Options & { close: () => void }) {
  const [original, setOriginal] = useState(!selected);
  const [translation, setTranslation] = useState(!selected && bilingual);
  const [minutes, setMinutes] = useState(selected ?? 0);
  const [source, setSource] = useState("0");
  const [format, setFormat] = useState("docx");
  const [includeCharts, setIncludeCharts] = useState(true);
  const canChart = !!minutes && (format === "docx" || format === "pdf");
  const [message, setMessage] = useState("");
  const [busy, setBusy] = useState(false);
  const copy = format === "notion";
  const captions = original || translation;
  const options = {
    original,
    translation,
    minutes: minutes || null,
    ...captionSource(captions ? source : "0", correction),
    input: captions ? input : null,
  };
  const file = useExportName({ number, revision }, options, !!minutes || captions);
  async function send() {
    if (busy || (!copy && !file.valid)) return;
    setBusy(true);
    setMessage("");
    try {
      const result = invoke<string | null>("export_meeting", {
        number,
        revision,
        format,
        options,
        includeCharts: canChart && includeCharts,
        fileStem: copy ? undefined : file.stem,
      });
      if (copy) {
        const blob = result.then((text) => new Blob([text ?? ""], { type: "text/plain" }));
        await navigator.clipboard.write([new ClipboardItem({ "text/plain": blob })]);
        setMessage("Markdown을 복사했습니다. Notion에 붙여넣으세요.");
      } else {
        const saved = await result;
        if (saved) setMessage("파일을 저장했습니다. " + saved);
      }
    } catch (e) {
      setMessage(String(e));
    } finally {
      setBusy(false);
    }
  }
  return (
    <LibraryDialog
      title="문서 내보내기"
      close={() => {
        if (!busy) close();
      }}
    >
      <p className="model">지정한 발언자의 이름·직책·소속도 포함됩니다. 문서는 저장 당시, 자막은 현재 지정을 사용합니다.</p>
      <fieldset disabled={busy} onChange={() => setMessage("")}>
        <label>
          파일 또는 클립보드
          <select value={format} onChange={(e) => setFormat(e.target.value)}>
            {Object.entries(formats).map(([k, v]) => (
              <option value={k} key={k}>
                {v}
              </option>
            ))}
          </select>
        </label>
        <label>
          내보낼 문서
          <select aria-label="내보낼 문서" value={minutes} disabled={!versions.length} onChange={(e) => setMinutes(Number(e.target.value))}>
            <option value={0}>포함 안 함</option>
            {versions.map((v) => (
              <option key={v.edition} value={v.edition}>
                {v.label} 버전 {v.edition}
              </option>
            ))}
          </select>
        </label>
        <div className="document-row">
          <label>
            <input type="checkbox" checked={original} onChange={(e) => setOriginal(e.target.checked)} /> 원문
          </label>
          <label>
            <input type="checkbox" checked={translation} onChange={(e) => setTranslation(e.target.checked)} /> 번역
          </label>
        </div>
        {canChart && (
          <label>
            <input type="checkbox" aria-label="비교 가능한 수치에 그래프 추가"
              checked={includeCharts} onChange={e => setIncludeCharts(e.target.checked)} /> 비교 가능한 수치에 그래프 추가
          </label>
        )}
        {(!!copies.length || correction > 0) && (
          <label>
            자막 버전
            <select disabled={!captions} value={source} onChange={(e) => setSource(e.target.value)}>
              <option value={0}>실시간 자막</option>
              {correction > 0 && <option value="corrected">교정본 {correction}</option>}
              {copies.map((v) => (
                <option key={v} value={v}>
                  정밀본 {v}
                </option>
              ))}
            </select>
          </label>
        )}
        {captions && (
          <p className="model">
            자막 범위 · {input ? sourceLabel[input] : "전체"}
            {input && !!minutes && " · 문서에는 모든 입력이 포함됩니다."}
          </p>
        )}
        {source === "corrected" && translation && bilingual && <p className="model">교정한 줄은 재번역 전까지 번역을 비워 둡니다.</p>}
        {Number(source) > 0 && captions && (
          <p className="model">원문에는 교정을 반영하고 정밀 번역이 없는 줄에는 기존 번역을 사용합니다.</p>
        )}
        {!copy && (!!minutes || captions) && <ExportName field={file} format={format} resetMessage={() => setMessage("")} />}
        <button className="primary" disabled={blocked || (!minutes && !captions) || (!copy && !file.valid)} onClick={() => void send()}>
          {copy ? "Notion용 복사" : "파일 저장"}
        </button>
      </fieldset>
      <p role="status" className="export-result">{message}</p>
    </LibraryDialog>
  );
}
