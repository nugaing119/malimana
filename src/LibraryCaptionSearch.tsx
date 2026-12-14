import { invoke } from "@tauri-apps/api/core";
import { useEffect, useRef, useState, type RefObject } from "react";
import { captionTimestamp } from "./LiveCaptionHistory";
import { libraryNumber, type LibraryCaptionCursor, type LibraryCaptionHit } from "./library";

import type { Criteria } from "./LibraryTools";

export type CaptionLookup = { filter: Criteria; query: string; cursor: LibraryCaptionCursor | null };
type Page = { hits: LibraryCaptionHit[]; next: LibraryCaptionCursor | null };

export function captionHitId(hit: LibraryCaptionCursor) {
  return `library-caption-${hit.number}-${hit.sequence}`;
}

function precedes(left: LibraryCaptionCursor, right: LibraryCaptionCursor) {
  return (right.created_at - left.created_at || right.number - left.number ||
    left.end_ms - right.end_ms || left.sequence - right.sequence) < 0;
}

export function useLibraryCaptionSearch(lookup: CaptionLookup | null, active: boolean, generation: number, refresh: string) {
  const [page, setPage] = useState<Page>({ hits: [], next: null });
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState("");
  const [shown, setShown] = useState<{ lookup: CaptionLookup; generation: number; refresh: string }>();
  const completed = useRef<{lookup:CaptionLookup;generation:number;refresh:string} | null>(null);
  const loadedThrough = useRef<LibraryCaptionCursor | null>(null);

  useEffect(() => {
    if (!lookup || !active) return;
    // Never append a later page to hits that came from a different draft status.
    const previous = completed.current;
    const returning = previous?.lookup === lookup || (!!lookup.cursor &&
      (previous?.refresh !== refresh || previous?.generation !== generation));
    const start = returning ? null : lookup.cursor;
    const through = returning ? loadedThrough.current : null;
    if (!returning && !start) {
      setPage({ hits: [], next: null });
      loadedThrough.current = null;
    }
    let current = true;
    setLoading(true);
    setError("");
    const { query, filter } = lookup;
    const request = { lookup, generation, refresh };
    setShown(request);
    async function load() {
      const hits: LibraryCaptionHit[] = [];
      let next = start;
      do {
        const result: Page = await invoke("search_library_captions", { query, cursor: next, filter });
        if (!current) return;
        hits.push(...result.hits);
        next = result.next;
      } while (next && through && precedes(next, through));
      completed.current = request;
      loadedThrough.current = hits.at(-1) ?? start;
      setPage(previous => {
        const combined = start ? [...previous.hits, ...hits] : hits;
        const unique = new Map(combined.map(hit => [captionHitId(hit), hit]));
        return { hits: [...unique.values()], next };
      });
    }
    void load().catch((failure) => {
      if (current) setError(String(failure));
    }).finally(() => {
      if (current) setLoading(false);
    });
    return () => { current = false; };
  }, [lookup, active, generation, refresh]);

  if (lookup && shown?.lookup.query !== lookup.query) return { hits: [], next: null, loading: true, error: "" };
  const pending = !!lookup && (shown?.lookup !== lookup || shown.generation !== generation || shown.refresh !== refresh);
  return { ...page, loading: loading || pending, error };
}

export function LibraryCaptionResults({ hits, busy, listRef, onOpen }: {
  hits: LibraryCaptionHit[];
  busy: boolean;
  listRef: RefObject<HTMLUListElement | null>;
  onOpen: (hit: LibraryCaptionHit, button: HTMLButtonElement) => void;
}) {
  return (
    <div className="library-caption-results">
      <h2>자막 본문 검색 결과</h2>
      <ul className="records" ref={listRef} aria-label="일치한 자막">
        {hits.map(hit => (
          <li key={`${hit.number}:${hit.sequence}`}>
            <button type="button" className="record-open" id={captionHitId(hit)} disabled={busy}
              onClick={event => onOpen(hit, event.currentTarget)}>
              <span className="library-caption-result-heading">
                <span className="library-number">{libraryNumber(hit.number)}</span>
                <strong>{hit.title}</strong>
                <span className="model">{captionTimestamp(hit.end_ms)}</span>
              </span>
              <span className="library-caption-excerpt">
                <span className="model">{hit.field === "original" ? "원문" : "번역"}</span>
                <span>{hit.excerpt}</span>
              </span>
            </button>
          </li>
        ))}
      </ul>
    </div>
  );
}
