import { Channel, invoke } from "@tauri-apps/api/core";
import { useEffect, useMemo, useRef, useState } from "react";
import { TermDialog } from "./CaptionTerms";
import { LibraryDialog } from "./LibraryTools";
import { captionTimestamp, inputLabel, isBilingual, type Row } from "./LiveCaptionHistory";
import type { GlossarySettings } from "./LiveGlossary";
import type { LibrarySelection } from "./library";
import "./caption-editor.css";

type Edit = {
  sequence: number;
  version: number;
  created_at: number;
  text: string | null;
  translation: string | null;
  warning: string | null;
  origin: string;
};
type Snapshot = { version: number; rows: Edit[] };
type Suggestion = { sequence: number; phrase: string; replacement: string; count: number };
type Gap = "failed" | "missing";
type QualityFilter = Gap | "repeated" | "money";
type Filter = "all" | "changed" | "review" | "picked" | QualityFilter;
type Flag = { sequence: number; gap?: Gap; repeated_from?: number; cross_input?: boolean; money?: boolean };
const labels: Record<QualityFilter, string> = {
  failed: "번역 실패",
  missing: "번역 누락",
  repeated: "반복 의심",
  money: "금액 대조",
};
const kinds = Object.keys(labels) as QualityFilter[];
function isQualityFilter(filter: Filter): filter is QualityFilter {
  return Object.hasOwn(labels, filter);
}
function matchesFlag(flag: Flag | undefined, filter: QualityFilter) {
  if (filter === "money") return !!flag?.money;
  return filter === "repeated" ? flag?.repeated_from !== undefined : flag?.gap === filter;
}
function flagLabel(flag: Flag) {
  const duplicate =
    flag.repeated_from === undefined
      ? ""
      : flag.repeated_from === flag.sequence
        ? "한 발언 안에서 문구 반복 의심"
        : flag.cross_input
          ? "두 입력 겹침 의심 · 발언 " + flag.repeated_from
          : "반복 의심 · 앞 발언 " + flag.repeated_from;
  return [flag.gap && labels[flag.gap], duplicate, flag.money && "금액 대조"].filter(Boolean).join(" · ");
}
type Props = {
  rows: Row[];
  source: LibrarySelection;
  initial: number | "quality";
  glossaries: GlossarySettings;
  onGlossariesChange: (g: GlossarySettings) => void;
  close: () => void;
  onVersion: (n: number) => void;
};
const pageSize = 30;

// Suggest the changed words, keeping both source spellings editable in the term dialog.
function phrasePair(before: string, after: string) {
  const a = before.trim().split(/\s+/),
    b = after.trim().split(/\s+/);
  let i = 0,
    j = 0;
  while (i < a.length && a[i] === b[i]) i++;
  while (j < Math.min(a.length, b.length) - i && a[a.length - 1 - j] === b[b.length - 1 - j]) j++;
  const words = (list: string[]) =>
    list
      .slice(i, list.length - j)
      .join(" ")
      .replace(/[.!?。]+$/, "");
  const old = words(a),
    next = words(b);
  return old && next && old.length <= 48 && next.length <= 48 && before.includes(old)
    ? { phrase: old, replacement: next }
    : { phrase: "", replacement: "" };
}

export default function CaptionEditor({
  rows,
  source,
  initial,
  glossaries,
  onGlossariesChange,
  close,
  onVersion,
}: Props) {
  const { number, revision } = source;
  const [base, setBase] = useState(0);
  const [edits, setEdits] = useState<Map<number, Edit>>();
  const [focus, setFocus] = useState(initial === "quality" ? rows[0].sequence : initial);
  const [draft, setDraft] = useState<string>();
  const [flags, setFlags] = useState<Map<number, Flag>>();
  const [checkError, setCheckError] = useState("");
  const [scan, rescan] = useState(0);
  const openQuality = useRef(initial === "quality");
  const [picked, setPicked] = useState(new Set<number>());
  const [issues, setIssues] = useState<Map<number, string>>();
  const [filter, filterBy] = useState<Filter>("all");
  const [query, search] = useState("");
  const [page, setPage] = useState(
    Math.floor(
      Math.max(
        0,
        rows.findIndex((r) => r.sequence === focus),
      ) / pageSize,
    ),
  );
  const [history, setHistory] = useState<Edit[]>();
  const [more, setMore] = useState(false);
  const [term, setTerm] = useState<{ row: Row; phrase: string; replacement: string }>();
  const [suggestions, suggest] = useState<Suggestion[]>([]);
  const [message, notify] = useState("");
  const [error, fail] = useState("");
  const [busy, wait] = useState(false);
  const [progress, report] = useState("");
  const [discard, setDiscard] = useState(false);
  const job = useRef<string | null>(null);
  const glossary = glossaries.glossaries.find((g) => g.id === glossaries.selected);
  const unregistered = useMemo(() => {
    const registered = new Set((glossary?.text ?? "").split(/[|,\n]/u).map((v) => v.trim().toLowerCase()));
    return suggestions.filter((s) => !registered.has(s.phrase.toLowerCase()));
  }, [suggestions, glossary]);
  const row = rows.find((r) => r.sequence === focus) ?? rows[0];
  const bilingual = isBilingual(row.direction);
  const visibleKinds = bilingual ? kinds : kinds.filter((kind) => kind !== "failed" && kind !== "missing");
  const edit = edits?.get(focus);
  const current = edit?.text ?? row.original;
  const text = draft ?? current;
  const dirty = text !== current;
  const scanning = !!edits && !flags && !checkError;
  const locked = busy || !edits || scanning;
  const selectedFlag = flags?.get(focus);
  const currentWarning = issues ? issues.get(focus) : edit?.warning;
  const earlier =
    selectedFlag?.repeated_from !== undefined && selectedFlag.repeated_from !== focus
      ? rows.find((item) => item.sequence === selectedFlag.repeated_from)
      : undefined;
  const counts = useMemo(() => {
    const counts = { failed: 0, missing: 0, repeated: 0, money: 0 };
    for (const flag of flags?.values() ?? []) {
      if (flag.money) counts.money++;
      if (flag.gap) counts[flag.gap]++;
      if (flag.repeated_from !== undefined) counts.repeated++;
    }
    return counts;
  }, [flags]);
  const target = { number, revision, base };
  const visible = useMemo(() => {
    const key = query.toLowerCase().trim();
    return rows.filter((r) => {
      const e = edits?.get(r.sequence);
      if (
        (isQualityFilter(filter) && !matchesFlag(flags?.get(r.sequence), filter)) ||
        (filter === "review" && !issues?.has(r.sequence)) ||
        (filter === "picked" && !picked.has(r.sequence)) ||
        (filter === "changed" && !e)
      )
        return false;
      return (
        !key ||
        [String(r.sequence), r.original, r.translation, e?.text, e?.translation].some((s) =>
          s?.toLowerCase().includes(key),
        )
      );
    });
  }, [rows, edits, picked, issues, query, filter, flags]);
  const last = Math.max(0, Math.ceil(visible.length / pageSize) - 1);
  const index = Math.min(page, last);

  useEffect(() => {
    let mounted = true;
    invoke<Snapshot>("caption_edits", { number, revision })
      .then((data) => {
        if (mounted) {
          setEdits(new Map(data.rows.map((r) => [r.sequence, r])));
          setBase(data.version);
          onVersion(data.version);
        }
      })
      .catch((e) => {
        if (mounted) fail(String(e));
      });
    return () => {
      mounted = false;
      if (job.current) void invoke("cancel_caption_job", { jobId: job.current }).catch(() => {});
    };
  }, [number, revision, onVersion]);

  useEffect(() => {
    if (!edits) return;
    let active = true;
    setCheckError("");
    setFlags(undefined);
    const jobId = crypto.getRandomValues(new Uint32Array(4)).join("-");
    let pending = true;
    suggest([]);
    invoke<{ flags: Flag[]; suggestions: Suggestion[] }>("caption_quality", {
      target: { number, revision, base },
      jobId,
    })
      .then(({ flags: items, suggestions }) => {
        if (!active) return;
        suggest(suggestions);
        const next = new Map(items.map((flag) => [flag.sequence, flag]));
        setFlags(next);
        if (openQuality.current) {
          openQuality.current = false;
          const kind = kinds.find((k) => items.some((item) => matchesFlag(item, k)));
          if (kind) showQuality(kind, next);
          else notify(bilingual ? "번역 실패·누락, 반복 의심, 금액 대조 항목이 없습니다." : "반복 의심과 금액 대조 항목이 없습니다.");
        }
      })
      .catch((e) => {
        if (active) setCheckError(String(e));
      })
      .finally(() => {
        pending = false;
      });
    return () => {
      active = false;
      if (pending) void invoke("cancel_caption_job", { jobId }).catch(() => {});
    };
  }, [edits, number, revision, base, scan, bilingual]);

  function showQuality(kind: QualityFilter, list = flags) {
    const first = rows.find((r) => matchesFlag(list?.get(r.sequence), kind));
    if (!first) return;
    search("");
    filterBy(kind);
    setPage(0);
    select(first.sequence);
  }
  function select(n: number) {
    setFocus(n);
    setDraft(undefined);
    setHistory(undefined);
    setDiscard(false);
    notify("");
    fail("");
  }
  function toggle(n: number) {
    const next = new Set(picked);
    if (!next.delete(n)) next.add(n);
    setPicked(next);
  }
  function requestClose() {
    if (busy && !job.current) return;
    if (dirty) {
      setDiscard(true);
      return;
    }
    close();
  }
  function apply(changes: Edit[]) {
    const next = new Map(edits);
    let latest = base;
    for (const change of changes) {
      if (change.text === null && change.translation === null) next.delete(change.sequence);
      else next.set(change.sequence, change);
      latest = Math.max(latest, change.version);
    }
    setEdits(next);
    setBase(latest);
    onVersion(latest);
    setDraft(undefined);
    setHistory(undefined);
    setIssues(undefined);
    setDiscard(false);
    if (
      isQualityFilter(filter) ||
      filter === "review" ||
      filter === "picked" ||
      (filter === "changed" && !next.has(focus))
    ) {
      filterBy("all");
      setPage(Math.floor(rows.indexOf(row) / pageSize));
    }
  }
  async function run(action: () => Promise<void>) {
    if (locked) return;
    wait(true);
    fail("");
    notify("");
    try {
      await action();
    } catch (e) {
      fail(String(e));
    } finally {
      job.current = null;
      wait(false);
      report("");
    }
  }
  function change(version?: number) {
    void run(async () => {
      const change = version === undefined ? { kind: "edit", text: text.trim() } : { kind: "restore", version };
      const saved = await invoke<Edit>("change_caption", { target, sequence: focus, change });
      apply([saved]);
      notify(
        version !== undefined
          ? "새 교정본으로 복원했습니다."
          : bilingual
            ? "교정을 저장했습니다. 필요하면 이 줄을 재번역하세요."
            : "교정을 저장했습니다. 원본은 유지됩니다.",
      );
    });
  }
  function readHistory(before?: number) {
    void run(async () => {
      const entries = await invoke<Edit[]>("caption_history", { number, revision, sequence: focus, before });
      setHistory(before ? [...(history ?? []), ...entries] : entries);
      setMore(entries.length === 20);
    });
  }
  function process(selection?: number[] | Gap) {
    if (selection && !bilingual) return;
    void run(async () => {
      const jobId = crypto.getRandomValues(new Uint32Array(4)).join("-");
      job.current = jobId;
      const common = { target, jobId, glossaryText: glossary?.text ?? "" };
      if (selection) {
        report("로컬 재번역 준비 중…");
        const progress = new Channel<[number, number]>();
        progress.onmessage = ([i, n]) => {
          if (job.current === jobId) report("재번역 " + i + " / " + n);
        };
        const scope = typeof selection === "string" ? { gap: selection } : { sequences: selection };
        const updated = await invoke<Edit[]>("translate_selected", { ...common, ...scope, progress });
        apply(updated);
        const translated = new Set(updated.map((item) => item.sequence));
        setPicked((prev) => new Set([...prev].filter((n) => !translated.has(n))));
        notify(updated.length + "줄을 재번역했습니다. 원본은 유지됩니다.");
      } else {
        report("금액·일정·의미·이름·용어 확인 중…");
        const alerts = await invoke<{ sequence: number; reason: string }[]>("check_captions", common);
        setIssues(new Map(alerts.map((i) => [i.sequence, i.reason])));
        filterBy("review");
        setPage(0);
        search("");
        if (alerts.length) select(alerts[0].sequence);
        notify("확인 후보 " + alerts.length + "줄 · 인명과 회사명은 원문과 대조하세요.");
      }
    });
  }
  return (
    <LibraryDialog title="자막 교정" close={requestClose}>
      <div className="edit-workspace">
        <div className="edit-toolbar">
          <span>
            {edits ? (
              <>
                교정본 {base || "없음"} · {edits.size}줄 변경
              </>
            ) : error ? (
              "교정본 조회 실패"
            ) : (
              "불러오는 중…"
            )}
          </span>
          <button
            className="minor"
            title={bilingual ? "금액·날짜·시각과 의미 반전, 이름·용어를 이 Mac에서 대조합니다." : "숫자·지명·이름·용어를 이 Mac에서 점검합니다."}
            disabled={locked || dirty}
            onClick={() => process()}
          >
            오류 검사
          </button>
          {bilingual && (
            <button className="minor" disabled={locked || dirty || !picked.size} onClick={() => process([...picked])}>
              선택 {picked.size}줄 재번역
            </button>
          )}
          {bilingual && picked.size > 0 && (
            <button className="minor" disabled={busy} onClick={() => setPicked(new Set())}>
              선택 해제
            </button>
          )}
        </div>
        {checkError && (
          <p className="error" role="alert">
            점검 결과를 열지 못했습니다. {checkError}
            <button className="minor" disabled={busy || dirty} onClick={() => rescan((n) => n + 1)}>
              점검 다시 시도
            </button>
          </p>
        )}
        {flags && (
          <div className="edit-quality" role="group" aria-label="현재 자막 점검 결과">
            {visibleKinds.map((kind) => (
              <button
                className="minor"
                key={kind}
                aria-pressed={filter === kind}
                disabled={locked || dirty || !counts[kind]}
                onClick={() => showQuality(kind)}
              >
                {labels[kind]} {counts[kind]}
              </button>
            ))}
            {bilingual && (filter === "failed" || filter === "missing") && counts[filter] > 0 && (
              <button
                className="primary"
                disabled={locked || dirty || !!query.trim()}
                onClick={() => process(filter)}
              >
                {filter === "failed" ? "실패 " + counts.failed + "줄 재번역" : "누락 " + counts.missing + "줄 번역"}
              </button>
            )}
            {(filter === "failed" || filter === "missing") && query.trim() && (
              <span>검색어를 지우면 해당 종류 전체를 처리할 수 있습니다.</span>
            )}
          </div>
        )}
        <div className="edit-status" role="status">
          {progress ||
            (scanning && (bilingual ? "번역과 반복 발언을 점검하는 중…" : "금액과 반복 발언을 점검하는 중…")) ||
            message ||
            (!edits && !error
              ? "교정본을 여는 중…"
              : bilingual
                ? "원본은 그대로 유지됩니다. 재번역에는 로컬 Qwen과 선택한 용어집을 사용합니다."
                : "원본은 유지됩니다. 다른 언어가 필요하면 보관함에서 정밀 번역을 선택하세요.")}
          {progress && <small>창을 닫으면 작업이 중단됩니다.</small>}
          {progress && (
            <button
              className="minor"
              onClick={() => {
                void invoke("cancel_caption_job", { jobId: job.current }).catch((e) => fail(String(e)));
              }}
            >
              작업 중단
            </button>
          )}
        </div>
        {error && (
          <p className="error" role="alert">
            {error}
          </p>
        )}
        {discard && (
          <div className="edit-toolbar" role="alert">
            저장하지 않은 교정을 버릴까요?
            <button className="minor" onClick={() => setDiscard(false)}>
              계속 편집
            </button>
            <button className="danger" onClick={close}>
              버리기
            </button>
          </div>
        )}
        {unregistered.length > 0 && (
          <details className="term-suggestions" open>
            <summary>자주 교정한 표현 {unregistered.length}개</summary>
            <p>
              보관함에서 같은 표기로 고친 발언을 모았습니다. 한영 표기를 확인하고 저장하면 다음 회의에 쓸 수 있습니다.
            </p>
            <div>
              {unregistered.map(({ phrase, replacement, count, sequence }) => (
                <button
                  key={phrase}
                  className="minor"
                  disabled={locked || dirty}
                  onClick={() => {
                    const original = rows.find((item) => item.sequence === sequence);
                    if (original) setTerm({ row: original, phrase, replacement });
                  }}
                >
                  {phrase} → {replacement} · {count}회
                </button>
              ))}
            </div>
          </details>
        )}
        <div className="edit-columns">
          <section className="edit-catalog" aria-label="교정할 발언">
            <div className="edit-search">
              <input
                type="search"
                placeholder="순번·자막 검색"
                aria-label="교정할 자막 검색"
                value={query}
                onChange={(e) => {
                  search(e.target.value);
                  setPage(0);
                }}
              />
              <select
                aria-label="교정 목록 필터"
                disabled={locked || dirty}
                value={filter}
                onChange={(e) => {
                  const next = e.target.value as Filter;
                  if (isQualityFilter(next)) showQuality(next);
                  else {
                    filterBy(next);
                    setPage(0);
                  }
                }}
              >
                <option value="all">전체 {rows.length}</option>
                <option value="changed">교정본 {edits?.size ?? 0}</option>
                {bilingual && <option value="picked">선택 {picked.size}</option>}
                {visibleKinds.map((kind) => (
                  <option key={kind} value={kind} disabled={!counts[kind]}>
                    {labels[kind]} {counts[kind]}
                  </option>
                ))}
                {issues && <option value="review">확인 필요 {issues.size}</option>}
              </select>
            </div>
            <div className="edit-list" key={index + filter + query}>
              {!visible.length && <p className="model">조건에 맞는 발언이 없습니다.</p>}
              {visible.slice(index * pageSize, (index + 1) * pageSize).map((r) => {
                const n = r.sequence;
                const patch = edits?.get(n);
                const flag = flags?.get(n);
                const warning = issues ? issues.get(n) : patch?.warning;
                return (
                  <div className="edit-line" key={n} data-active={n === focus}>
                    {bilingual && <input
                      type="checkbox"
                      aria-label={"발언 " + n + " 선택"}
                      disabled={locked || dirty}
                      checked={picked.has(n)}
                      onChange={() => toggle(n)}
                    />}
                    <button
                      className="edit-open"
                      disabled={busy || dirty}
                      aria-pressed={n === focus}
                      onClick={() => select(n)}
                    >
                      <small>
                        {n} · {captionTimestamp(r.end_ms ?? 0)} {patch && "· 교정본"}
                      </small>
                      <span>{patch?.text ?? r.original}</span>
                      {flag && <small className="flag-label">{flagLabel(flag)}</small>}
                      {warning && <small className="quality-warning">{warning}</small>}
                    </button>
                  </div>
                );
              })}
            </div>
            <div className="edit-pager">
              <button className="minor" disabled={index === 0} onClick={() => setPage(index - 1)}>
                이전
              </button>
              <span>
                {index + 1} / {last + 1}
              </span>
              <button className="minor" disabled={index === last} onClick={() => setPage(index + 1)}>
                다음
              </button>
            </div>
          </section>
          <section key={focus} aria-label="발언 교정" className="edit-detail">
            <h3>
              발언 {focus} · {captionTimestamp(row.end_ms ?? 0)}
            </h3>
            <div className="edit-original">
              <strong>원본</strong>
              <p>{row.original}</p>
              {row.translation && <p className="model">{row.translation}</p>}
            </div>
            {selectedFlag && (
              <div className="flag-evidence">
                <strong>{flagLabel(selectedFlag)}</strong>
                {selectedFlag.money && (
                  <p>
                    음성 인식 단계에서 금액이나 통화가 달라질 수 있습니다. 번역이 원문과 같아도 회의 자료와
                    대조하세요.
                  </p>
                )}
                {selectedFlag.gap === "failed" && row.translation_error && <p>{row.translation_error}</p>}
                {earlier && (
                  <>
                    <p>
                      {captionTimestamp(earlier.end_ms ?? 0)} {earlier.input && inputLabel[earlier.input]} ·{" "}
                      {edits?.get(earlier.sequence)?.text ?? earlier.original}
                    </p>
                    <button
                      className="minor"
                      disabled={locked || dirty}
                      onClick={() => {
                        search("");
                        filterBy("all");
                        setPage(Math.floor(rows.indexOf(earlier) / pageSize));
                        select(earlier.sequence);
                      }}
                    >
                      앞 발언 보기
                    </button>
                  </>
                )}
                {selectedFlag.repeated_from !== undefined && (
                  <p>실제로 반복한 말일 수 있습니다. 자동으로 삭제하지 않습니다.</p>
                )}
              </div>
            )}
            {currentWarning && <p className="quality-warning">{currentWarning}</p>}
            <label>
              교정할 원문
              <textarea
                rows={3}
                disabled={locked}
                value={text}
                onChange={(e) => {
                  setDraft(e.target.value);
                  setDiscard(false);
                  notify("");
                }}
              />
            </label>
            <div className="edit-toolbar">
              <button
                className="primary"
                disabled={locked || !dirty || !text.trim() || text.trim() === current}
                onClick={() => change(text.trim() === row.original ? 0 : undefined)}
              >
                교정 저장
              </button>
              {dirty ? (
                <button
                  className="minor"
                  onClick={() => {
                    setDraft(undefined);
                    setDiscard(false);
                  }}
                >
                  편집 취소
                </button>
              ) : (
                <>
                  {bilingual && (
                    <button className="minor" disabled={locked} onClick={() => process([focus])}>
                      이 줄 재번역
                    </button>
                  )}
                  <button className="minor" disabled={locked || !edit} onClick={() => change(0)}>
                    원본 복원
                  </button>
                </>
              )}
            </div>
            {dirty ? (
              <p className="model">저장하거나 편집을 취소한 뒤 다른 발언을 선택하세요.</p>
            ) : (
              edit && (bilingual || edit.translation) && (
                <div className="edit-translation">
                  <strong>{edit.translation ? "재번역" : "재번역 필요"}</strong>
                  <p>{edit.translation ?? "교정 전 번역은 위 원본에만 표시됩니다."}</p>
                </div>
              )
            )}
            <div className="edit-toolbar">
              <button
                className="minor"
                disabled={locked || dirty || !edit?.text}
                onClick={() => setTerm({ row, ...phrasePair(row.original, current) })}
              >
                교정한 표현 등록
              </button>
              <button
                className="minor"
                disabled={locked || dirty}
                onClick={() => (history ? setHistory(undefined) : readHistory())}
              >
                {history ? "이력 닫기" : "수정 이력"}
              </button>
            </div>
            <p className="model">용어집 · {glossary?.name ?? "선택 안 함"}</p>
            {history && (
              <section className="edit-history">
                {!history.length && <p>이 발언의 수정 이력이 없습니다.</p>}
                {history.map((entry) => (
                  <div key={entry.version}>
                    <strong>
                      교정본 {entry.version} · {entry.origin}
                    </strong>
                    <small>{new Date(entry.created_at).toLocaleString("ko-KR")}</small>
                    <p>{entry.text ?? row.original}</p>
                    {(bilingual || entry.translation) && (
                      <p className="model">{entry.translation ?? (entry.text ? "재번역 전" : row.translation)}</p>
                    )}
                    <button className="minor" disabled={locked || dirty} onClick={() => change(entry.version)}>
                      이 버전 복원
                    </button>
                  </div>
                ))}
                {more && (
                  <button
                    className="minor"
                    disabled={locked || dirty}
                    onClick={() => readHistory(history.at(-1)?.version)}
                  >
                    이력 더 보기
                  </button>
                )}
              </section>
            )}
          </section>
        </div>
        <p className="model">
          교정본은 이 Mac의 보관함에 저장합니다. 에이전트 공유와 문서 내보내기에서 ‘교정본’을 선택하세요.
        </p>
      </div>
      {term && (
        <TermDialog
          value={glossaries}
          selection={term}
          source={source}
          disabled={busy}
          onChange={(g) => {
            onGlossariesChange(g);
            setIssues(undefined);
            filterBy("all");
            notify("용어집에 저장했습니다.");
          }}
          close={() => setTerm(undefined)}
        />
      )}
    </LibraryDialog>
  );
}
