import { citationCorrections } from "./citation-corrections";
import { useEffect, useMemo, useRef, useState } from "react";
import { documentName, documentNames, entryNames, isSection, sectionNames, sections, type DocumentType } from "./document-types";
import { EntryEvidence, evidenceError } from "./EntryEvidence";
import { LibraryDialog } from "./LibraryTools";
import type { LibraryDetails } from "./library";
import type { Draft, Entry } from "./MeetingEditor";
import "./note-editor.css";

export default function NoteEditor({
  draft,
  details,
  close,
  submit,
  busy,
  error,
}: {
  draft: Draft;
  details: LibraryDetails;
  close: () => void;
  submit: (draft: Draft) => void;
  busy: boolean;
  error: string;
}) {
  const [body, setBody] = useState(draft.body);
  const [corrections, setCorrections] = useState(draft.corrections);
  const [sourceError, setSourceError] = useState(false);
  const [requested, request] = useState(0);
  const { number, revision } = details;
  const { savedCorrection } = draft;
  useEffect(() => {
    if (!requested || !savedCorrection) return;
    let active = true;
    citationCorrections({number, revision}, savedCorrection, "saved")
      .then(map => { if (active) setCorrections(map); })
      .catch(() => { if (active) setSourceError(true); });
    return () => { active=false; };
  }, [requested, savedCorrection, number, revision]);
  const type = body.document_type ?? "meeting";
  const headings = sections[type];
  const hasOtherSections = body.entries.some(e => e.section && !isSection(type, e.section));
  const [cancel, setCancel] = useState(false);
  const byId = useMemo(() => new Map(details.session.captions.map(c => [c.sequence, c])), [details.session.captions]);
  // Keep expansion and focus with the same entry when an earlier row is removed.
  // These keys are local to this dialog and are not part of the saved document.
  const [fields, setFields] = useState(() =>
    draft.body.entries.map((row, id) => ({id, reference: row.sequence?.toString() ?? ""})));
  const nextKey = useRef(fields.length);
  const update = (i: number, change: Partial<Entry>) =>
    setBody({ ...body, entries: body.entries.map((e, index) => (index === i ? { ...e, ...change } : e)) });
  function editReference(i: number, reference: string) {
    setFields(fields.map((field, n) => n === i ? { ...field, reference } : field));
    update(i, {sequence: /^\d+$/.test(reference) ? Number(reference) : null});
  }
  const errors = body.entries.map((row,i) =>
    fields[i].reference && !Number.isSafeInteger(row.sequence)
      ? "발언 순번은 0 이상의 정수로 입력하세요."
      : evidenceError(row, byId, !!draft.imported));
  const invalid = !body.title.trim() || (!!draft.imported && !body.entries.length) ||
    body.entries.some((entry, i) => !entry.text.trim() || errors[i]);
  function dismiss() {
    if (!busy) body === draft.body ? close() : setCancel(true);
  }
  return (
    <LibraryDialog title={documentName(body) + " 편집"} close={dismiss}>
      <form className="draft-editor"
        onSubmit={(e) => {
          e.preventDefault();
          if (invalid || busy) return;
          const entries = body.entries.map(row => row.section && !isSection(type, row.section)
            ? { ...row, section: undefined } : row);
          submit({ base: draft.base, body: { ...body, entries }, imported: draft.imported });
        }}
      >
        <div className="draft-summary">
          <strong>{draft.imported ? "Codex 초안" : "문서 편집"} · {body.entries.length}개 항목</strong>
          {savedCorrection && <span>저장 당시 교정본 {savedCorrection}</span>}
          {draft.imported && <span>{draft.imported.correction ? "교정본 " + draft.imported.correction : "원본"} · 근거를 펼쳐 수치와 표현을 확인하세요.</span>}
        </div>
        {draft.requestedBase !== undefined && draft.requestedBase !== draft.base && <p role="alert" className="error">
          초안 요청 후 문서가 변경됐습니다. 최신 {draft.base}판을 확인하세요. 저장하면 기존 판을 유지하고 새 판을 추가합니다.
        </p>}
        {sourceError && <p className="error" role="alert">
          저장 당시 교정본을 읽지 못해 원문만 표시합니다.{" "}
          <button type="button" className="minor" disabled={busy}
            onClick={() => { setSourceError(false); request(value => value + 1); }}>다시 읽기</button>
        </p>}
        <fieldset disabled={busy}>
          <div className="draft-fields">
            <label>문서 유형
              <select aria-label="문서 유형" value={type}
                onChange={e => setBody({...body, document_type: e.target.value as DocumentType})}>
                {Object.entries(documentNames).map(([key,label]) => <option key={key} value={key}>{label}</option>)}
              </select>
            </label>
            <label>문서 제목
              <input required maxLength={240} value={body.title}
                onChange={e => setBody({ ...body, title: e.target.value })} />
            </label>
            <label>작성 기준일
              <input type="date" value={body.date} onChange={e => setBody({ ...body, date: e.target.value })} />
            </label>
            <label>참석자
              <input value={body.attendees} maxLength={4000}
                onChange={e => setBody({ ...body, attendees: e.target.value })} />
            </label>
          </div>
          {hasOtherSections && <p className="model" role="status">새 유형에 없는 소제목은 저장할 때 일반 항목으로 바뀝니다. 본문과 근거는 유지됩니다.</p>}
          {body.entries.map((row, i) => (
            <section className="note-entry" key={fields[i].id} aria-label={"항목 " + (i + 1)}>
              <div className="entry-heading">
                <label>
                  항목 {i + 1}
                  <select value={isSection(type,row.section) ? row.section : row.kind}
                    onChange={e => {
                      const value = e.target.value;
                      update(i, isSection(type,value)
                        ? {kind:"summary",section:value}
                        : {kind:value as Entry["kind"],section:undefined});
                    }}>
                    {headings.map(id => <option key={id} value={id}>{sectionNames[id]}</option>)}
                    {Object.entries(entryNames(type)).map(([key,label]) =>
                      <option key={key} value={key}>{label}</option>)}
                  </select>
                </label>
                <button type="button" className="minor" aria-label={"항목 " + (i + 1) + " 삭제"}
                  onClick={() => {
                    setFields(fields.filter((_, n) => n !== i));
                    setBody({ ...body, entries: body.entries.filter((_, n) => n !== i) });
                  }}>
                  항목 삭제
                </button>
              </div>
              <textarea
                aria-label={"항목 내용 " + (i + 1)}
                required
                rows={3}
                value={row.text}
                onChange={(e) => update(i, { text: e.target.value })}
              />
              <div className="document-row">
                <label>
                  담당자
                  <input value={row.owner} onChange={(e) => update(i, { owner: e.target.value })} />
                </label>
                <label>
                  기한
                  <input value={row.due} onChange={(e) => update(i, { due: e.target.value })} />
                </label>
              </div>
              <EntryEvidence row={row} item={i + 1} captions={byId} corrections={corrections}
                reference={fields[i].reference} editReference={value => editReference(i, value)}
                onExpand={() => { if (savedCorrection && !requested) request(1); }}
                sourceStatus={savedCorrection && !corrections && !sourceError ? "저장 당시 교정본을 확인하고 있습니다." : undefined}
                error={errors[i]} update={fields => update(i, fields)} />
            </section>
          ))}
        </fieldset>
        <footer>
          {error && (
            <p role="alert" className="error">
              {error}
            </p>
          )}
          {cancel ? (
            <>
              <p>저장하지 않은 편집 내용을 버릴까요?</p>
              <button type="button" className="minor" onClick={() => setCancel(false)}>
                계속 편집
              </button>{" "}
              <button type="button" className="danger" onClick={close}>
                버리기
              </button>
            </>
          ) : (
            <>
              <button
                type="button"
                className="minor"
                disabled={busy}
                onClick={() => {
                  setFields([...fields, {id:nextKey.current++, reference:""}]);
                  setBody({
                    ...body,
                    entries: [...body.entries, { kind: type==="meeting" ? "action" : "summary",
                      section: body.entries.length ? undefined : headings[0],
                      text: "", owner: "", due: "", sequence: null }],
                  });
                }}
              >
                항목 추가
              </button>{" "}
              <button className="primary" disabled={busy || invalid}>
                새 버전 저장
              </button>
            </>
          )}
        </footer>
      </form>
    </LibraryDialog>
  );
}
