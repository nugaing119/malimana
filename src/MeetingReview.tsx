import { invoke } from "@tauri-apps/api/core";
import { useEffect, useMemo, useRef, useState } from "react";
import type { LibraryDetails } from "./library";
import type { Entry, Version } from "./MeetingEditor";
import { captionTimestamp, inputLabel, isBilingual } from "./LiveCaptionHistory";
import { LibraryDialog } from "./LibraryTools";
import { documentName, entryNames, sectionNames } from "./document-types";
import { meetingChanges } from "./meeting-changes";
import "./meeting-review.css";

type Props = {
  mode: "review" | "compare";
  details: LibraryDetails;
  selected?: Version;
  versions: Version[];
  blocked: boolean;
  onCorrection: (version: number) => void;
  close: () => void;
};

function Compare({ versions, selected, close }: Props & { selected: Version }) {
  const [newer, choose] = useState(selected === versions.at(-1) ? versions[0] : selected);
  const previous = versions.filter((v) => v.edition < newer.edition);
  const [base, setBase] = useState(selected.edition < newer.edition ? selected : previous[0]);
  const changes = useMemo(() => meetingChanges(base.body.entries, newer.body.entries), [base, newer]);
  const changed = changes.filter((c) => c.before && c.after).length;
  const added = changes.filter((c) => !c.before).length;
  const meta = (
    [
      ["title", "문서 제목"],
      ["date", "작성 기준일"],
      ["attendees", "참석자"],
    ] as const
  ).filter(([key]) => base.body[key] !== newer.body[key]);
  const [limit, more] = useState(25);
  function column(v: Version, entry?: Entry) {
    return (
      <div>
        <strong>
          버전 {v.edition}
          {entry && " · " + (entry.section ? sectionNames[entry.section] : entryNames(v.body.document_type ?? "meeting")[entry.kind])}
        </strong>
        <p>{entry?.text ?? "해당 항목 없음"}</p>
        {entry && (
          <>
            {(entry.owner || entry.due) && (
              <div>
                담당 {entry.owner || "미지정"} · 기한 {entry.due || "미지정"}
              </div>
            )}
            {entry.sequence != null && (
              <small>근거 발언 {[...(entry.related_sequences ?? []), entry.sequence].join(", ")}</small>
            )}
          </>
        )}
      </div>
    );
  }
  return (
    <LibraryDialog title="문서 버전 비교" close={close}>
      <div className="review-columns">
        <label>
          이전 버전
          <select
            value={base.edition}
            onChange={(e) => {
              setBase(previous[Number(e.target.selectedIndex)]);
              more(25);
            }}
          >
            {previous.map((v) => (
              <option key={v.edition} value={v.edition}>
                버전 {v.edition}
              </option>
            ))}
          </select>
        </label>
        <label>
          새 버전
          <select
            value={newer.edition}
            onChange={(e) => {
              const i = e.target.selectedIndex;
              choose(versions[i]);
              setBase(versions[i + 1]);
              more(25);
            }}
          >
            {versions.slice(0, -1).map((v) => (
              <option key={v.edition} value={v.edition}>
                버전 {v.edition}
              </option>
            ))}
          </select>
        </label>
      </div>
      <p className="model">
        같은 근거 발언을 기준으로 본문, 구분, 담당자와 기한을 비교합니다. 근거 순번이 바뀌면 삭제와 추가로 나뉠 수
        있습니다.
      </p>
      {documentName(base.body) !== documentName(newer.body) && <div className="review-columns">
        <div>문서 유형 · {documentName(base.body)}</div>
        <div>문서 유형 · {documentName(newer.body)}</div>
      </div>}
      {meta.map(([key, label]) => (
        <div key={key} className="review-columns">
          <div>
            {label} · {base.body[key] || "미지정"}
          </div>
          <div>
            {label} · {newer.body[key] || "미지정"}
          </div>
        </div>
      ))}
      <h3>
        변경 {changed} · 추가 {added} · 삭제 {changes.length - changed - added}
      </h3>
      {!changes.length && <p>문서 항목이 같습니다.</p>}
      {changes.slice(0, limit).map(({ before, after }, i) => (
        <section className="review-change" key={i}>
          <b>{before ? (after ? "변경" : "삭제") : "추가"}</b>
          <div className="review-columns">
            {column(base, before)}
            {column(newer, after)}
          </div>
        </section>
      ))}
      {changes.length > limit && (
        <button className="minor" onClick={() => more(limit + 25)}>
          변경 더 보기
        </button>
      )}
    </LibraryDialog>
  );
}

type Candidate = {
  sequence: number;
  edited?: string;
  suggestion?: string;
  tokens: string[];
  original_tokens?: string[];
  warnings?: string[];
};
type Mention = {sequence:number; text:string};
const reasons = {
  count: "수량 차이",
  name: "비슷한 이름",
  name_count: "이름·수량 차이",
  duration: "시간 단위 확인",
};
type Pair = {kind:keyof typeof reasons; left:Mention; right:Mention};
type Review = { checked: number[]; lines: Candidate[]; base: number; comparisons?: Pair[] };

// Several differing values in the same two utterances share a single jump.
function pairedLines(pairs: Pair[] = []) {
  const byLine = new Map<number, Map<number, Pair[]>>();
  function add(pair:Pair) {
    const {left,right}=pair;
    const peers=byLine.get(left.sequence) ?? new Map<number,Pair[]>();
    const rows=peers.get(right.sequence) ?? [];
    rows.push(pair);
    peers.set(right.sequence,rows);
    byLine.set(left.sequence,peers);
  }
  for(const pair of pairs) {
    add(pair);
    add({kind:pair.kind,left:pair.right,right:pair.left});
  }
  return byLine;
}
type Filter = "context" | "compare" | "terms" | "warnings" | "numbers" | "all";
const filters: Record<Filter, string> = {
  context: "문맥 확인",
  compare: "표기 대조",
  terms: "교정 후보",
  warnings: "수치 확인",
  numbers: "수치·버전",
  all: "전체 발언",
};

function ReviewDialog({ details, selected, blocked, close, onCorrection }: Props) {
  const { number, revision, session } = details;
  const captions = session.captions;
  const context = useMemo(() => new Set(selected?.outline?.context ?? []), [selected]);
  const [filter, setFilter] = useState<Filter>(context.size ? "context" : "terms");
  const [pendingOnly, pending] = useState(false);
  const [data, update] = useState<Review>();
  const [index, focus] = useState(0);
  const [draft, type] = useState<string>();
  const [busy, wait] = useState(false);
  const [retry, reload] = useState(0);
  const [message, notify] = useState("");
  const [error, fail] = useState("");
  const [discard, confirm] = useState(false);

  useEffect(() => {
    if (blocked) return;
    let current = true;
    const jobId = crypto.randomUUID();
    fail("");
    void invoke<number>("caption_edit_version", { number, revision })
      .then(async (base) => {
        if (!current) return;
        const result = await invoke<Review>("technical_review", { target: { number, revision, base }, jobId });
        if (current) {
          update({ ...result, base });
          if (!context.size && !result.lines.some((line) => line.suggestion)) {
            setFilter(current => current === "terms" ? (result.comparisons?.length ? "compare" : "all") : current);
          }
        }
      })
      .catch((e) => {
        if (current) fail(String(e));
      });
    return () => {
      current = false;
      void invoke("cancel_caption_job", { jobId }).catch(() => {});
    };
  }, [number, revision, retry, blocked]);

  const byId = useMemo(() => new Map(data?.lines.map((l) => [l.sequence, l])), [data]);
  const paired = useMemo(() => pairedLines(data?.comparisons), [data?.comparisons]);
  const position = useMemo(() => new Map(captions.map((c,i) => [c.sequence,i])), [captions]);
  const checked = useMemo(() => new Set(data?.checked), [data]);
  const groups = useMemo(() => {
    const sets: Record<Filter, number[]> = { context: [], compare: [], terms: [], warnings: [], numbers: [], all: [] };
    captions.forEach(({ sequence }, pos) => {
      if (pendingOnly && checked.has(sequence)) return;
      sets.all.push(pos);
      if (context.has(sequence)) sets.context.push(pos);
      if (paired.has(sequence)) sets.compare.push(pos);
      const line = byId.get(sequence);
      if (line?.suggestion) sets.terms.push(pos);
      if (line?.warnings?.length) sets.warnings.push(pos);
      if (line?.tokens.length || line?.original_tokens?.length) sets.numbers.push(pos);
    });
    return sets;
  }, [byId, context, paired, captions, checked, pendingOnly]);
  const visible = groups[filter];
  const pos = Math.min(index, visible.length - 1);
  const at = visible[pos];
  const row = captions[at];
  const references = useMemo(
    () =>
      selected?.body.entries.filter(
        (entry) => entry.sequence === row?.sequence || entry.related_sequences?.includes(row?.sequence),
      ) ?? [],
    [row, selected],
  );
  const line = byId.get(row?.sequence);
  const peers = paired.get(row?.sequence);
  const original = row?.original ?? "";
  const current = line?.edited ?? original;
  const proposal = line?.suggestion ?? current;
  const text = draft ?? proposal;
  const dirty = draft !== undefined && text !== proposal;
  const done = checked.has(row?.sequence);
  const locked = busy || !data || blocked;
  const page = Math.floor(Math.max(0, pos) / 8) * 8;
  function jump(next: number) {
    focus(next);
    type(undefined);
    notify("");
    fail("");
    confirm(false);
  }
  const currentHeading = useRef<HTMLHeadingElement>(null);
  const pendingFocus = useRef<number | undefined>(undefined);
  useEffect(() => {
    if (row && pendingFocus.current === row.sequence) {
      pendingFocus.current = undefined;
      currentHeading.current?.focus();
    }
  }, [row]);
  function openPeer(target: number) {
    if (dirty || locked) return;
    const dest=position.get(target);
    if (dest === undefined) return;
    pendingFocus.current = target;
    const next = visible.indexOf(dest);
    if (next >= 0) jump(next);
    else {
      pending(false);
      setFilter("all");
      jump(dest);
    }
  }
  function dismiss() {
    if (busy) return;
    if (dirty) confirm(true);
    else close();
  }
  async function act(edit: boolean) {
    if (!data || !row || locked) return;
    wait(true);
    fail("");
    notify("");
    const target = { number, revision, base: data.base };
    const sequence = row.sequence;
    try {
      if (edit) {
        const change =
          text.trim() === original ? { kind: "restore", version: 0 } : { kind: "edit", text: text.trim() };
        const saved = await invoke<{ version: number }>("change_caption", { target, sequence, change });
        onCorrection(saved.version);
        type(undefined);
        // Keep the edited row in view even if it is no longer a candidate.
        update(undefined);
        pending(false);
        setFilter("all");
        focus(at);
        notify("발언 " + sequence + " · 교정본 " + saved.version + " 저장 완료. 확인 후 완료 표시를 눌러 주세요.");
        reload((n) => n + 1);
      } else {
        await invoke("check_technical_line", { target, sequence, checked: !done });
        const next = new Set(checked);
        if (done) next.delete(sequence);
        else next.add(sequence);
        update({ ...data, checked: [...next] });
        notify("발언 " + sequence + (done ? " 확인 취소" : " 확인 완료") + " · 원문과 교정본은 유지됩니다.");
        type(undefined);
      }
    } catch (e) {
      fail(String(e));
    } finally {
      wait(false);
    }
  }
  function neighbor(i: number, label: string) {
    const adjacent = captions[i];
    if (!adjacent) return null;
    return (
      <p className="review-context">
        <strong>
          {label} #{adjacent.sequence} · {adjacent.input && inputLabel[adjacent.input]}
        </strong>
        {byId.get(adjacent.sequence)?.edited ?? adjacent.original}
      </p>
    );
  }
  return (
    <LibraryDialog title={selected ? documentName(selected.body)+" 검수" : "자막 검수"} close={dismiss}>
      <div className="technical-review">
        <p className="model">
          {selected ? documentName(selected.body)+" " + selected.edition + "판의 문맥 표시와 최신 자막 교정본을 비교합니다."
            : "자막의 기술 용어와 숫자·단위를 앞뒤 발언과 대조하세요."} 확인 표시는 발언별로 저장됩니다.
        </p>
        {error && (
          <p role="alert" className="error">
            {error}{" "}
            <button
              className="minor"
              disabled={busy || dirty}
              onClick={() => {
                update(undefined);
                reload((n) => n + 1);
              }}
            >
              다시 읽기
            </button>
          </p>
        )}
        {blocked ? (
          <p>진행 중인 작업이 끝나면 검수할 수 있습니다.</p>
        ) : (
          !data && !error && <p role="status">이 Mac에서 기술 용어를 확인하고 있습니다.</p>
        )}
        {data && (
          <>
            <div className="review-options">
              {(Object.keys(filters) as Filter[]).filter(key => selected || key !== "context").map((key) => (
                <button
                  key={key}
                  className="minor"
                  disabled={locked || dirty}
                  aria-pressed={filter === key}
                  onClick={() => {
                    setFilter(key);
                    jump(0);
                  }}
                >
                  {filters[key]} {groups[key].length}
                </button>
              ))}
              <label>
                <input
                  type="checkbox"
                  checked={pendingOnly}
                  disabled={locked || dirty}
                  onChange={(e) => {
                    pending(e.target.checked);
                    jump(0);
                  }}
                />{" "}
                미확인만
              </label>
            </div>
            <div className="review-pagination">
              <button className="minor" disabled={locked || dirty || pos <= 0} onClick={() => jump(pos - 1)}>
                이전 발언
              </button>
              <span>
                {pos + 1} / {visible.length} · 전체 확인 {checked.size} / {captions.length}
              </span>
              <button
                className="minor"
                disabled={locked || dirty || pos >= visible.length - 1}
                onClick={() => jump(pos + 1)}
              >
                다음 발언
              </button>
            </div>
            <div className="review-sequences">
              {visible.slice(page, page + 8).map((n, i) => {
                const seq = captions[n].sequence;
                return (
                  <button
                    key={seq}
                    disabled={locked || dirty}
                    className="minor review-row"
                    aria-pressed={at === n}
                    onClick={() => jump(page + i)}
                  >
                    {checked.has(seq) ? "✓ " : ""}#{seq}
                  </button>
                );
              })}
            </div>
            {!row ? (
              <p>{filter === "compare" && !pendingOnly
                ? "비슷한 이름이나 다른 수량·시간 표기가 연결된 발언이 없습니다."
                : "이 조건에 맞는 발언이 없습니다. 다른 항목을 선택하세요."}</p>
            ) : (
              <>
                <h3 ref={currentHeading} tabIndex={-1}>
                  발언 {row.sequence} · {captionTimestamp(row.end_ms ?? 0)}
                  {done && " · 확인 완료"}
                </h3>
                {peers && (
                  <section className="review-pairs" aria-label="대조할 발언">
                    <p>같은 대상과 조건인지 확인하세요. 표기가 달라도 맞을 수 있습니다.</p>
                    {[...peers].map(([seq, differences]) => {
                      const peerAt = position.get(seq);
                      if (peerAt === undefined) return null;
                      const peer = captions[peerAt];
                      const edited = byId.get(seq)?.edited;
                      return (
                        <div className="review-pair" key={seq}>
                          <div className="review-pair-body">
                            {differences.map(({kind,left,right},i) => (
                              <div className="review-values" key={i}>
                                <strong>{reasons[kind]}</strong>
                                <span>#{left.sequence} {left.text}</span>
                                <span>#{right.sequence} {right.text}</span>
                              </div>
                            ))}
                            <p>{edited ?? peer.original}</p>
                          </div>
                          <button className="minor" aria-label={"대조 발언 #"+seq+" 열기"}
                            disabled={locked || dirty} onClick={() => openPeer(seq)}>
                            {checked.has(seq) ? "✓ " : ""}#{seq} 열기
                            <small>{captionTimestamp(peer.end_ms ?? 0)}{edited ? " · 교정" : ""}</small>
                          </button>
                        </div>
                      );
                    })}
                  </section>
                )}
                {selected && !!references.length && (
                  <div className="review-note">
                    <strong>선택한 {documentName(selected.body)} {selected.edition}판</strong>
                    {references.map((entry, i) => (
                      <p key={i}>{entry.text}</p>
                    ))}
                  </div>
                )}
                {neighbor(at - 1, "앞 발언")}
                <div className="review-columns">
                  <div className="review-original">
                    <strong>저장된 원문</strong>
                    <p>{original}</p>
                    {line?.edited && (
                      <>
                        <strong>현재 교정문</strong>
                        <p>{line.edited}</p>
                      </>
                    )}
                  </div>
                  <label>
                    {line?.suggestion ? "교정 후보" : "직접 교정"}
                    <textarea
                      rows={4}
                      value={text}
                      disabled={locked}
                      onChange={(e) => {
                        type(e.target.value);
                        confirm(false);
                      }}
                    />
                  </label>
                </div>
                {!!line?.warnings?.length && (
                  <div className="review-warning" role="note" aria-label="수치 확인 이유">
                    <strong>수치 확인</strong>
                    {line.warnings.map(reason => <p key={reason}>{reason}</p>)}
                  </div>
                )}
                {line?.original_tokens && (
                  <p className="review-units">
                    원문 표기{" "}
                    {line.original_tokens.length
                      ? line.original_tokens.map((t, i) => <code key={i}>{t}</code>)
                      : "없음"}
                  </p>
                )}
                {line && (!!line.tokens.length || !!line.original_tokens) && (
                  <p className="review-units">
                    {line.original_tokens ? "교정본 표기 " : "대조할 표기 "}
                    {line.tokens.length ? line.tokens.map((t, i) => <code key={i}>{t}</code>) : "없음"}
                  </p>
                )}
                {neighbor(at + 1, "뒤 발언")}
                <p className="model">
                  ‘확인 완료’는 내용 변경 없이 표시만 남깁니다. 후보를 적용하려면 ‘교정 저장’을 누르세요. 숫자와
                  모델명은 원본 자료와 대조하세요.
                  {isBilingual(session.direction) && " 교정한 줄의 이전 번역은 원본에만 남습니다."}
                </p>
              </>
            )}
          </>
        )}
        <footer>
          {message && <p role="status">{message}</p>}
          {discard ? (
            <>
              <p>입력한 교정 내용을 버리고 닫을까요?</p>
              <button className="minor" onClick={() => confirm(false)}>
                계속 검수
              </button>
              <button className="danger" onClick={close}>
                버리고 닫기
              </button>
            </>
          ) : (
            <div className="review-options">
              {row && (
                <>
                  <button className="minor" disabled={locked || dirty} onClick={() => void act(false)}>
                    {done ? "확인 취소" : "확인 완료"}
                  </button>
                  {dirty && (
                    <button className="minor" disabled={locked} onClick={() => type(undefined)}>
                      입력 취소
                    </button>
                  )}
                  <button
                    className="primary"
                    disabled={locked || !text.trim() || text.trim() === current}
                    onClick={() => void act(true)}
                  >
                    교정 저장
                  </button>
                </>
              )}
            </div>
          )}
        </footer>
      </div>
    </LibraryDialog>
  );
}

export default function MeetingReview(props: Props) {
  return props.mode === "compare" && props.selected ? <Compare {...props} selected={props.selected} /> : <ReviewDialog {...props} />;
}
