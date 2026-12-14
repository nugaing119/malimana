import { useId, useRef, useState } from "react";
import { captionTimestamp, inputLabel, type SavedSession } from "./LiveCaptionHistory";
import type { Entry } from "./MeetingEditor";

type Captions = ReadonlyMap<number, SavedSession["captions"][number]>;

export function evidenceError(row: Entry, captions: Captions, imported: boolean) {
  const related = row.related_sequences ?? [];
  if (row.sequence === null && (imported || related.length))
    return "대표 근거 발언 순번을 입력하세요.";
  if (row.sequence !== null && !captions.has(row.sequence))
    return "저장된 자막에 없는 순번입니다. 대표 근거를 확인하세요.";
  if (row.sequence !== null && related.includes(row.sequence))
    return "대표 근거와 추가 근거가 중복됩니다. 순번을 바꾸거나 추가 근거를 해제하세요.";
  if (related.some(n => !captions.has(n))) return "저장된 자막에 없는 추가 근거를 해제하세요.";
}

type Props = {
  row: Entry;
  item: number;
  captions: Captions;
  corrections?: ReadonlyMap<number, string>;
  error?: string;
  sourceStatus?: string;
  reference: string;
  editReference: (value: string) => void;
  onExpand: () => void;
  update: (fields: Partial<Entry>) => void;
};

export function EntryEvidence({ row, item, captions, corrections, sourceStatus, onExpand, error, reference, editReference, update }: Props) {
  const [open, setOpen] = useState(false);
  const panel = useId();
  const trigger = useRef<HTMLButtonElement>(null);
  const extra = row.related_sequences ?? [];
  const count = extra.length + Number(row.sequence !== null);
  const primary = row.sequence === null ? undefined : captions.get(row.sequence);
  const summary = count ? "근거 " + count + "개" : "근거 연결";
  const action = open ? "접기" : "펼치기";

  function citation(n: number, main: boolean) {
    const caption = captions.get(n);
    const fixed = corrections?.get(n);
    return (
      <div className={main ? "primary-evidence" : "extra-evidence"} key={n}>
        <div className="citation-heading">
          <strong>{main ? "대표" : "추가"} #{n}</strong>
          {caption?.end_ms != null && <span>종료 {captionTimestamp(caption.end_ms)}</span>}
          {caption?.input && <span>{inputLabel[caption.input]}</span>}
          {!main && <button type="button" className="minor"
            aria-label={"근거 " + n + " 연결 해제"}
            onClick={() => {
              trigger.current?.focus();
              update({ related_sequences: extra.filter(value => value !== n) });
            }}>연결 해제</button>}
        </div>
        {fixed && <p className="citation-corrected"><strong>교정문</strong> {fixed}</p>}
        <p className="citation-original"><strong>원문</strong> {caption?.original ?? "해당 순번이 없습니다."}</p>
      </div>
    );
  }

  return (
    <div className="entry-evidence">
      <button ref={trigger} type="button" className="evidence-toggle" aria-controls={panel}
        aria-expanded={open} aria-label={"항목 " + item + " " + summary + " " + action} aria-describedby={primary ? panel+"-primary" : undefined}
        onClick={() => { if (!open) onExpand(); setOpen(!open); }}>
        <strong>{summary}</strong>
        {primary && <span id={panel+"-primary"}>대표 #{primary.sequence}{primary.end_ms != null && " · " + captionTimestamp(primary.end_ms)}</span>}
        <span className="evidence-action">{action}</span>
      </button>
      {error && <p className="error" id={panel + "-error"} role="alert">{error}</p>}
      <div id={panel} hidden={!open} className="evidence-panel">
        {open && <>
          <label>대표 근거 발언 순번
            <input type="text" inputMode="numeric" value={reference}
              aria-label={"항목 " + item + " 대표 근거 발언 순번"}
              aria-invalid={!!error} aria-describedby={error ? panel + "-error" : undefined}
              onChange={e => editReference(e.target.value)}/>
          </label>
          {sourceStatus && <p className="model" role="status">{sourceStatus}</p>}
          {row.sequence !== null && citation(row.sequence,true)}
          {extra.map(n => citation(n,false))}
        </>}
      </div>
    </div>
  );
}
