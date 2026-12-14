import { prepareDraft } from "./prepare-draft";
import { useState } from "react";
import { libraryNumber, type LibraryDetails } from "./library";
import { LibraryDialog } from "./LibraryTools";
import type { Draft } from "./MeetingEditor";

export default function ImportDraft({ details, correction, base, close, preview }: {
  details: LibraryDetails;
  correction: number;
  base: number;
  close: () => void;
  preview: (draft: Draft) => void;
}) {
  const [raw, type] = useState("");
  const [error, fail] = useState("");
  const [pending, wait] = useState(false);
  const { number, revision } = details;
  async function check() {
    wait(true);
    fail("");
    try {
      preview(await prepareDraft(raw,details,correction,base));
    } catch (e) {
      fail(e instanceof Error ? e.message : String(e));
      wait(false);
    }
  }
  return <LibraryDialog title="Codex 초안 가져오기" close={() => { if (!pending) close(); }}>
    <p>{libraryNumber(number)} · 버전 {revision}의 ‘보관함용 요청 복사’로 받은 JSON을 붙여 넣으세요.
      근거를 확인한 뒤 ‘새 버전 저장’을 눌러야 이 Mac에 저장됩니다.</p>
    <label>Codex 응답
      <textarea value={raw} disabled={pending} rows={9} autoComplete="off" spellCheck={false}
        onChange={e => {type(e.target.value); fail("");}} />
    </label>
    {error && <p role="alert" className="error">{error}</p>}
    <footer><button className="primary" disabled={!raw.trim() || pending} onClick={check}>근거 확인</button></footer>
  </LibraryDialog>;
}
