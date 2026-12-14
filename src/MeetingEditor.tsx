import { cancelDraft } from "./CodexConnection";
import { invoke } from "@tauri-apps/api/core";
import { lazy, Suspense, useEffect, useMemo, useState } from "react";
import { captionTimestamp, isBilingual, type AudioInput } from "./LiveCaptionHistory";
import { type Meetings } from "./MeetingTools";
import type { LibraryDetails, SharedSelection } from "./library";
import { documentName, entryNames, type DocumentType, type NoteSection } from "./document-types";

const MeetingRequest = lazy(() => import("./MeetingRequest"));
const NoteEditor = lazy(() => import("./NoteEditor"));
const MeetingExport = lazy(() => import("./MeetingExport"));
const ImportDraft = lazy(() => import("./ImportDraft"));
const MeetingReview = lazy(() => import("./MeetingReview"));
const kinds = entryNames("meeting");
export type Entry = {
  kind: keyof typeof kinds;
  section?: NoteSection;
  text: string;
  owner: string;
  due: string;
  sequence: number | null;
  related_sequences?: number[];
};
type Body = { document_type?: DocumentType; title: string; date: string; attendees: string; entries: Entry[] };
export type Version = {
  edition: number;
  outline?: {
    context?: number[];
    highlights: { entry: number; label: string; text: string }[];
    sections: { title: string; entries: number[] }[];
  };
  speakers?: Record<number, string>;
  bookmarks?:number[];
  origin: string;
  created_at: number;
  refinement: number | null;
  correction?: number;
  missed: number;
  unverified?: { first: string; last: string; pass: "records" | "actions"; reason: string }[];
  body: Body;
};
export type DraftDelivery = {
  requestId: string;
  target: { number: number; revision: number; view_id: string | null };
};
export type Draft = {
  base: number;
  body: Body;
  imported?: { correction: number | null };
  corrections?: Map<number, string>;
  savedCorrection?: number;
  delivery?: DraftDelivery;
  requestedBase?: number;
};

export function LibraryMinutes({
  requestExport,
  shared, requestBlocked, reviewRequest,
  onCorrection,
  attendees,
  correction,
  details,
  meetings,
  blocked,
  onJump,
  onChange,
  input,
}: {
  details: LibraryDetails;
  requestExport?: () => void;
  shared?: SharedSelection | null;
  requestBlocked?: boolean;
  reviewRequest?: {id:string; handled:()=>void};
  onCorrection: (version: number) => void;
  meetings: Meetings;
  correction: number;
  attendees: string;
  blocked: boolean;
  onJump: (n: number) => void;
  onChange: () => void;
  input: AudioInput | null;
}) {
  const { number, revision, session } = details;
  const { job } = meetings;
  const own = job?.number === number && job.revision === revision;
  const finished = own && !job.running ? job.id : null;
  const [versions, setVersions] = useState<Version[]>([]);
  const [copies, setCopies] = useState<number[]>([]);
  const [edition, select] = useState(0);
  const [panel, setPanel] = useState<"review" | "compare">();
  const [editing, edit] = useState<Draft>();
  const [importing, setImporting] = useState(false);
  const [error, setError] = useState("");
  const [saving, setSaving] = useState(false);
  const [ready, setReady] = useState(false);
  const latest = versions[0];
  const selected = versions.find((v) => v.edition === edition) ?? latest;
  const body = selected?.body;
  const label = documentName(body);
  const preparation = !session.finished_at ? "자막을 종료하고 보관함을 갱신하세요."
    : saving ? "문서를 저장하는 중…"
    : job?.running ? "정밀 번역이 끝나면 자막을 검수할 수 있습니다."
    : blocked ? "진행 중인 작업을 마친 뒤 검수하세요."
    : !ready ? (error ? "기록을 다시 열어 주세요." : "저장한 문서와 자막 버전을 확인하는 중…")
    : "";
  const disabled = !!preparation;
  const captions = useMemo(() => new Map(session.captions.map((row) => [row.sequence, row])), [session]);
  useEffect(() => {
    let active = true;
    if (!session.finished_at) return;
    setReady(false);
    Promise.all([
      invoke<Version[]>("note_versions", { number, revision }),
      invoke<{ edition: number }[]>("caption_refinements", { number, revision }),
    ])
      .then(([list, items]) => {
        if (active) {
          setVersions(list);
          setCopies(items.map((i) => i.edition));
          setReady(true);
          setError("");
        }
      })
      .catch((e) => {
        if (active) setError(String(e));
      });
    return () => {
      active = false;
    };
  }, [number, revision, finished, session.finished_at]);
  async function save(draft?: Draft) {
    setSaving(true);
    setError("");
    try {
      const next = await invoke<Version>(draft ? "save_note" : "restore_note", {
        number,
        revision,
        ...(draft ?? { base: latest.edition, edition: selected.edition }),
      });
      const delivery=editing?.delivery;
      if (delivery) {
        // Only release the request whose contents the user actually saved.
        // A lost acknowledgement must not cause the save to run twice.
        await cancelDraft(delivery, true).catch(() => {
          setError("문서는 저장됐습니다. 초안 수신 상태를 다시 확인하세요.");
        });
      }
      setVersions((current) => [next, ...current]);
      select(0);
      edit(undefined);
      onChange();
    } catch (e) {
      setError(String(e));
    } finally {
      setSaving(false);
    }
  }
  return (
    <>
    {shared && <Suspense fallback={<p role="status">문서 요청을 준비하고 있습니다.</p>}>
      <MeetingRequest key={[number,revision,shared.view?.id].join("-")} shared={shared} details={details} reviewRequest={reviewRequest}
        base={latest?.edition ?? 0} correction={correction} finished={!!session.finished_at}
        blocked={disabled || !!requestBlocked || !!panel || !!editing || importing} preview={edit}/>
    </Suspense>}
    <section className="library-tool-panel library-notes">
      <h2>{body ? label : "자막 검수와 문서"}</h2>
      {panel && <Suspense fallback={<p role="status">검수 화면을 여는 중…</p>}>
        <MeetingReview key={selected?.edition ?? 0} mode={panel} details={details} selected={selected}
          versions={versions} blocked={disabled}
          onCorrection={onCorrection}
          close={() => setPanel(undefined)} />
      </Suspense>}
      {error && !editing && (
        <p role="alert" className="error">
          {error}
        </p>
      )}
      {body && (
        <>
          <select aria-label={label+" 버전"} value={selected.edition} onChange={(e) => select(Number(e.target.value))}>
            {versions.map((v) => (
              <option key={v.edition} value={v.edition}>
                {documentName(v.body)} 버전 {v.edition} · {v.origin}
              </option>
            ))}
          </select>
          <div className="library-detail-actions">
            <button className="minor" disabled={disabled} onClick={() => setPanel("review")}>{label} 검수</button>
            {versions.length > 1 && (
              <button className="minor" disabled={disabled} onClick={() => setPanel("compare")}>버전 비교</button>
            )}
          </div>
          <details>
            <summary>{label} 보기 · {body.entries.length}개 항목</summary>
            <p className="model">
              {new Date(selected.created_at).toLocaleString("ko-KR")}{" "}
              {selected.correction && " · 교정본 " + selected.correction}
              {selected.refinement && " · 정밀본 " + selected.refinement} · 원문과 대조하세요.
            </p>
            {body.entries.some((e) => e.related_sequences?.length) && (
              <p className="model">
                여러 발언을 연결한 항목은 아래 근거 번호를 눌러 각각 확인하세요.
              </p>
            )}
            <h3>{body.title}</h3>
            <p>{[body.date, body.attendees].filter(Boolean).join(" · ")}</p>
            {!!selected.missed && (
              <div className="unverified">
                <p role="alert">생성 당시 확인하지 못한 구간 {selected.missed}개</p>
                {selected.unverified?.map(({ first, last, pass, reason }, i) => (
                  <div key={i}>
                    <p className="model">
                      {pass === "records" ? "결정·요약" : "할 일"} · {reason}
                    </p>
                    <div className="note-evidence">
                      {[...new Set([first, last])].map(
                        (n, index) =>
                          captions.has(Number(n)) && (
                            <button key={n} className="minor" onClick={() => onJump(Number(n))}>
                              {first === last ? "발언" : index === 0 ? "시작" : "끝"} {n}
                            </button>
                          ),
                      )}
                    </div>
                  </div>
                ))}
              </div>
            )}
            {!!selected.outline?.highlights.length && (
              <section className="note-brief" aria-label="핵심 요약">
                <h3>핵심 요약</h3>
                {selected.outline.highlights.map(({ entry, label, text }) => {
                  const row = body.entries[entry];
                  const seq = row.sequence;
                  const content = <><strong>{label}</strong><span>{text}</span></>;
                  return seq !== null && captions.has(seq) ? (
                    <button key={entry} onClick={() => onJump(seq)} title={"근거 발언 " + seq + " 열기"}>
                      {content}<small>#{seq}</small>
                    </button>
                  ) : <div key={entry}>{content}</div>;
                })}
              </section>
            )}
            {(selected.outline?.sections ?? Object.entries(kinds).map(([kind, title]) => ({
              title, entries: body.entries.flatMap((row, i) => row.kind === kind ? [i] : []),
            }))).map(({ title: label, entries }, sectionIndex) => {
              const items = entries.map(index => body.entries[index]);
              return items.length ? (
                <section key={sectionIndex} className="note-topic">
                  <h3>{label}</h3>
                  <ul>
                    {items.map((row, i) => {
                      const evidence = [...(row.related_sequences ?? []), row.sequence];
                      return (
                        <li key={i}>
                          {evidence.some(n=>n!==null&&selected.bookmarks?.includes(n))&&<strong className="important-tag">★ 중요</strong>}
                          <span style={{ whiteSpace: "pre-wrap" }}>{row.text}</span>
                          {evidence.map(
                            (n) =>
                              n !== null &&
                              selected.speakers?.[n] && (
                                <div className="note-speaker" key={n}>
                                  발언자 · {selected.speakers[n]} (발언 {n})
                                </div>
                              ),
                          )}
                          {row.owner && <div>담당 · {row.owner}</div>}
                          {row.due && <div>기한 · {row.due}</div>}
                          <div className="note-evidence">
                            {evidence.map((n) => {
                              const caption = n === null ? undefined : captions.get(n);
                              return (
                                caption && (
                                  <button
                                    key={caption.sequence}
                                    className="minor evidence"
                                    onClick={() => onJump(caption.sequence)}
                                  >
                                    근거 {caption.sequence} · {captionTimestamp(caption.end_ms ?? 0)}
                                  </button>
                                )
                              );
                            })}
                          </div>
                        </li>
                      );
                    })}
                  </ul>
                </section>
              ) : null;
            })}
          </details>
        </>
      )}
      <div className="library-detail-actions">
        {!body && <button className="minor" disabled={disabled} onClick={() => setPanel("review")}>자막 검수</button>}
        <button className="minor" disabled={disabled} onClick={() => setImporting(true)}>Codex 초안 가져오기</button>
        {selected === latest ? (
          <button
            className="minor"
            disabled={disabled}
            onClick={() =>
              edit({
                base: latest?.edition ?? 0,
                savedCorrection: latest?.correction,
                body: body ?? {
                  title: details.title,
                  date: new Date(session.created_at).toLocaleDateString("sv-SE"),
                  attendees,
                  entries: [],
                },
              })
            }
          >
            {body ? label + " 편집" : "문서 직접 작성"}
          </button>
        ) : (
          <button className="minor" disabled={disabled} onClick={() => void save()}>
            새 버전으로 복원
          </button>
        )}
        <Suspense fallback={<span role="status">내보내기 준비 중…</span>}>
          <MeetingExport
            bilingual={isBilingual(session.direction)}
            onOpenHandled={!disabled ? requestExport : undefined}
            {...{ number, revision, input, copies, correction }}
            versions={versions.map(v => ({edition:v.edition, label:documentName(v.body)}))}
            selected={selected?.edition}
            blocked={blocked || saving}
          />
        </Suspense>
      </div>
      {importing && <Suspense fallback={<p role="status">초안 가져오기를 준비하는 중…</p>}>
        <ImportDraft details={details} correction={correction} base={latest?.edition ?? 0}
        close={() => setImporting(false)} preview={d => { setImporting(false); edit(d); }} />
      </Suspense>}
      {editing && <Suspense fallback={<p role="status">문서 편집을 준비하고 있습니다.</p>}>
        <NoteEditor
          draft={editing}
          details={details}
          close={() => edit(undefined)}
          submit={(d) => void save(d)}
          busy={saving}
          error={error}
        />
      </Suspense>}
      {preparation && <p role="status" className="model">{preparation}</p>}
    </section>
    </>
  );
}
