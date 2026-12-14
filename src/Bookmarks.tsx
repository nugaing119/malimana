import { invoke } from "@tauri-apps/api/core";
import { createContext, useContext, useEffect, useMemo, useRef, useState } from "react";
import { LibraryDialog } from "./LibraryTools";
import type { Row } from "./LiveCaptionHistory";
import type { LibrarySelection } from "./library";

const changed = "malimana-bookmarks-changed";
const pageSize = 25;
const translationListeners = new Set<(sequence: number) => void>();
export function translationArrived(sequence: number) {
  for (const notify of translationListeners) notify(sequence);
}
type Line = Pick<Row, "sequence" | "original" | "translation" | "end_ms" | "speaker">;
export function useBookmarks(id: string | null | undefined, visible: boolean, record?: LibrarySelection) {
  const number = record?.number,
    revision = record?.revision;
  const key = JSON.stringify([id, number, revision]);
  const [state, setState] = useState<{ key: string; ids: Set<number> }>();
  const [error, fail] = useState("");
  const [feedback, say] = useState("");
  const [saving, wait] = useState(false);
  const savingRef = useRef(false);
  const current = useRef(key);
  current.current = key;
  const ids = state?.key === key ? state.ids : undefined;
  useEffect(() => {
    let ticket = 0;
    function refresh() {
      if (!id || !visible) return;
      const request = ++ticket;
      invoke<number[]>("caption_bookmarks", { id, record: number === undefined ? null : { number, revision } })
        .then((data) => {
          if (ticket === request) {
            setState({ key, ids: new Set(data) });
            fail("");
          }
        })
        .catch((e) => {
          if (ticket === request) fail(String(e));
        });
    }
    refresh();
    function sync(e: Event) {
      if ((e as CustomEvent).detail === id) refresh();
    }
    window.addEventListener(changed, sync);
    return () => {
      ++ticket;
      window.removeEventListener(changed, sync);
    };
  }, [id, key, number, revision, visible]);
  useEffect(() => {
    say("");
    fail("");
    if (!id) setState(undefined);
  }, [key]);
  useEffect(() => {
    if (feedback) {
      const t = setTimeout(() => say(""), 2200);
      return () => clearTimeout(t);
    }
  }, [feedback]);
  async function toggle(sequence: number) {
    if (!id || !ids || savingRef.current) return;
    savingRef.current = true;
    wait(true);
    fail("");
    const marked = !ids.has(sequence);
    try {
      await invoke("set_caption_bookmark", {
        id,
        record: number === undefined ? null : { number, revision },
        sequence,
        marked,
      });
      if (current.current === key) {
        const next = new Set(ids);
        if (marked) next.add(sequence);
        else next.delete(sequence);
        setState({ key, ids: next });
        say("발언 " + sequence + (marked ? " 중요 표시" : " 표시 해제"));
      }
      window.dispatchEvent(new CustomEvent(changed, { detail: id }));
    } catch (e) {
      if (current.current === key) fail(String(e));
    } finally {
      savingRef.current = false;
      wait(false);
    }
  }
  return { id, ids, error, fail, feedback, saving, toggle };
}
export const BookmarkContext = createContext<ReturnType<typeof useBookmarks> | null>(null);

export function Star({ sequence }: { sequence: number }) {
  const state = useContext(BookmarkContext);
  if (!state?.ids) return null;
  const active = state.ids.has(sequence);
  return (
    <button
      type="button"
      className="caption-star"
      title={active ? "중요 표시 해제" : "중요 발언 표시"}
      aria-pressed={active}
      disabled={state.saving}
      aria-label={"발언 " + sequence + " 중요 표시"}
      onClick={() => void state.toggle(sequence)}
    >
      {active ? "★" : "☆"}
    </button>
  );
}

export function MarkMenu({ rows, jump, latest }: { rows?: Row[]; jump: (seq: number) => void; latest?: number }) {
  const state = useContext(BookmarkContext);
  const [open, setOpen] = useState(false);
  const [live, setLive] = useState<{ rows: Line[]; total: number }>();
  const [query, search] = useState("");
  const [page, setPage] = useState(0);
  const id = state?.id;
  const ids = state?.ids;
  const fail = state?.fail;
  useEffect(() => {
    if (!open || rows || !id) return;
    let ticket = 0;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const refresh = () => {
      timer = undefined;
      const request = ++ticket;
      invoke<[Line[], number]>("bookmarked_rows", { id, query: query.trim(), page })
        .then(([rows, total]) => {
          if (ticket === request) {
            setLive({ rows, total });
            if (page && page * pageSize >= total) setPage(Math.max(0, Math.ceil(total / pageSize) - 1));
          }
        })
        .catch((e) => {
          if (ticket === request) {
            fail?.(String(e));
            setOpen(false);
          }
        });
    };
    const updated = (sequence: number) => {
      if (ids?.has(sequence) && timer === undefined) timer = setTimeout(refresh, 100);
    };
    translationListeners.add(updated);
    refresh();
    return () => {
      ++ticket;
      clearTimeout(timer);
      translationListeners.delete(updated);
    };
  }, [open, id, rows, ids, query, page, fail]);
  useEffect(() => {
    if (!open) {
      setLive(undefined);
      search("");
      setPage(0);
    }
  }, [open]);
  useEffect(() => setOpen(false), [id]);
  const marked = useMemo(
    () =>
      open && rows
        ? rows.filter(
            (row) =>
              ids?.has(row.sequence) &&
              [row.original, row.translation, row.speaker, String(row.sequence)].some((t) =>
                t?.toLowerCase().includes(query.trim().toLowerCase()),
              ),
          )
        : [],
    [open, rows, ids, query],
  );
  const total = rows ? marked.length : (live?.total ?? 0);
  const last = Math.max(0, Math.ceil(total / pageSize) - 1);
  const index = Math.min(page, last);
  const entries = rows ? marked.slice(index * pageSize, (index + 1) * pageSize) : (live?.rows ?? []);
  if (!state || !id) return null;
  return (
    <div className="mark-tools">
      {latest !== undefined && (
        <button
          className="minor mark-latest"
          aria-pressed={ids?.has(latest) ?? false}
          disabled={!ids || state.saving}
          aria-keyshortcuts="Control+Alt+Meta+B"
          onClick={() => void state.toggle(latest)}
          title="최근 확정 발언 중요 표시 또는 해제 (⌃⌥⌘B)"
        >
          ★ 최근 발언
        </button>
      )}
      <button type="button" className="minor mark-open" disabled={!ids?.size} onClick={() => setOpen(true)}>
        중요 발언 {ids?.size ?? 0}
      </button>
      {state.error && (
        <span role="alert" className="error">
          {state.error}
        </span>
      )}
      <span role="status" className="mark-feedback">
        {state.feedback}
      </span>
      {open && (
        <LibraryDialog title="중요 발언" close={() => setOpen(false)}>
          <input
            type="search"
            aria-label="중요 발언 검색"
            placeholder="원문·번역·순번 검색"
            value={query}
            onChange={(e) => {
              search(e.target.value);
              setPage(0);
            }}
          />
          <p className="model">발언을 누르면 해당 자막으로 이동합니다.</p>
          {!live && !rows ? (
            <p role="status">불러오는 중…</p>
          ) : !entries.length ? (
            <p>일치하는 중요 발언이 없습니다.</p>
          ) : null}
          {entries.map((row) => (
            <div key={row.sequence} className="marked-row">
              <Star sequence={row.sequence} />
              <button
                className="open-mark"
                onClick={() => {
                  setOpen(false);
                  jump(row.sequence);
                }}
              >
                <small>
                  발언 {row.sequence} · {Math.floor((row.end_ms ?? 0) / 60000)}분{" "}
                  {Math.floor((row.end_ms ?? 0) / 1000) % 60}초 {row.speaker}
                </small>
                <span>{row.original}</span>
                {row.translation && <span className="model">{row.translation}</span>}
              </button>
            </div>
          ))}
          {last > 0 && (
            <footer>
              <button className="minor" disabled={index === 0} onClick={() => setPage(index - 1)}>
                이전
              </button>{" "}
              {index + 1} / {last + 1}{" "}
              <button className="minor" disabled={index === last} onClick={() => setPage(index + 1)}>
                다음
              </button>
            </footer>
          )}
        </LibraryDialog>
      )}
    </div>
  );
}
