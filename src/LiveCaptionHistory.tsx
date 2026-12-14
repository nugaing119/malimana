import {BookmarkContext, MarkMenu, Star,useBookmarks} from "./Bookmarks";
import { ComparedLine, ComparisonContext } from "./CaptionRefinements";
import { AddTerm,EditLine } from "./CaptionTerms";
import { captionPageSize, type CaptionWindow } from "./live-caption-window";
import { invoke } from "@tauri-apps/api/core";
import { memo, useCallback, useContext, useDeferredValue, useEffect, useId, useLayoutEffect, useMemo, useRef, useState, type RefObject, type UIEvent } from "react";
import { Virtuoso, type Components, type ContextProp, type ItemProps, type ListProps, type VirtuosoHandle } from "react-virtuoso";
import type { Direction } from "./History";
import { formatLibraryCitation, libraryNumber, type LibraryItem } from "./library";
import { TranslationSpinner } from "./TranslationSpinner";
import { whisperTranslatorLabel, type WhisperTranslator } from "./whisper-translation";
import "./live-library.css";

export type AudioInput = "microphone" | "system";
export type Source = AudioInput | "both";
export type LiveDirection = Direction | "ko-ko" | "en-en";
export function isBilingual(direction: LiveDirection | undefined) {
  return direction === "ko-en" || direction === "en-ko";
}
export type LiveEngine = "whisper_small" | "whisper_medium" | "whisper_turbo_fp16" | "whisper_turbo_q5" | "cohere_transcribe_2" | "apple_speech";
export const liveEngineLabel: Record<LiveEngine, string> = {
  whisper_small: "Whisper Small",
  whisper_medium: "Whisper Medium",
  whisper_turbo_fp16: "Whisper Turbo FP16",
  whisper_turbo_q5: "Whisper Turbo Q5",
  cohere_transcribe_2: "Cohere Transcribe 2B Q8",
  apple_speech: "Apple",
};
export const historyEngineLabel = { ...liveEngineLabel, apple_speech: "Apple SpeechTranscriber" };
export const directionLabels: Record<LiveDirection, string> = {
  "ko-en": "한국어 → 영어",
  "en-ko": "영어 → 한국어",
  "ko-ko": "한국어 → 한국어",
  "en-en": "영어 → 영어",
};
export const sourceLabel: Record<Source, string> = {
  microphone: "마이크만",
  system: "시스템 소리만",
  both: "둘 다",
};
export const inputLabel: Record<AudioInput, string> = {
  microphone: "마이크",
  system: "시스템 소리",
};

export type Row = {
  echoOf?: number;
  speaker?: string;
  sequence: number;
  original: string;
  recognized?: string;
  checkPrevious?: { sequence: number; text: string };
  finalized: boolean;
  direction: LiveDirection;
  input?: AudioInput;
  end_ms?: number;
  translation?: string | null;
  translation_error?: string | null;
};

type SessionSummary = {
  id: string;
  created_at: number;
  finished_at: number | null;
  incomplete: boolean;
  source: Source;
  direction: LiveDirection;
  engine?: LiveEngine;
  whisper_translator?: WhisperTranslator;
};
export type SavedSession = SessionSummary & {
  spellings?: Record<number, string>;
  boundary_checks?: Record<number, number>;
  captions: Omit<Row, "finalized" | "direction">[];
  caption_version?: number;
};

export function savedCaptionRows(session: SavedSession | null | undefined): Row[] {
  if (!session) return [];
  const checks = session.boundary_checks;
  const lines = checks && new Map(session.captions.map(row => [row.sequence, row.original]));
  return session.captions.map(caption => {
    const previous = checks?.[caption.sequence];
    const text = previous !== undefined ? lines?.get(previous) : undefined;
    return {
      ...caption, finalized: true, direction: session.direction,
      recognized: session.spellings?.[caption.sequence],
      checkPrevious: previous !== undefined && text ? {sequence: previous, text} : undefined,
    };
  });
}
type Cursor = Pick<SessionSummary, "created_at" | "id">;

export function captionTimestamp(ms: number) {
  const seconds = Math.floor(ms / 1000);
  return [
    Math.floor(seconds / 3600),
    Math.floor(seconds / 60) % 60,
    seconds % 60,
  ].map((part) => String(part).padStart(2, "0")).join(":");
}

type CaptionRange = {
  from: number;
  to: number;
  complete: boolean;
  pickLabel?: string;
  onPick: (sequence: number) => void;
};

type CaptionView = "original" | "translation" | "both";
const captionViews: Record<CaptionView, string> = { original: "원문만", translation: "번역만", both: "원문과 번역" };

function inCaptionRange(index: number, range?: CaptionRange) {
  return range && index >= range.from && index <= range.to ? true : undefined;
}

type CiteCaption = (sequence: number) => void;

const CaptionRow = memo(function CaptionRow({ row, index, busy, range, view, onCite }: {
  row: Row;
  index: number;
  busy: boolean;
  range?: CaptionRange;
  view: CaptionView;
  onCite?: CiteCaption;
}) {
  // WebKit can reuse the old grid row height when a comparison arrives.
  // Lay out the new edition as a fresh pane while keeping the list and its scroll position.
  const comparison = useContext(ComparisonContext);
  const [revealed, reveal] = useState<number>();
  if (row.echoOf !== undefined && revealed !== row.sequence) {
    return <div className="pane caption-pane folded-caption">
      <small className="live-input">
        <span className="caption-time">{captionTimestamp(row.end_ms ?? 0)}</span>
        {row.input && <span className="caption-input-label" data-input={row.input}>{inputLabel[row.input]}</span>}
      </small>
      <Star sequence={row.sequence}/>
      <div className="caption-text">
        <button className="minor" data-expand onClick={()=>reveal(row.sequence)}>두 입력 겹침 · 앞 발언 {row.echoOf} · 펼치기</button>
      </div>
    </div>;
  }
  const [originalLanguage, targetLanguage] = row.direction.split("-");
  const translates = originalLanguage !== targetLanguage;
  const translating = row.finalized && busy && row.translation == null && row.translation_error == null;
  const displayTranslation = translates && view !== "original" && (row.translation || row.translation_error || translating);
  const displayOriginal = !translates || view !== "translation" || !row.translation;
  const originalClass = translates && view !== "original" ? "live-original" : "live-translation live-monolingual";
  const boundary = range && index === range.from
    ? range.complete && index === range.to ? "시작과 끝" : "구간 시작"
    : range?.complete && index === range.to ? "구간 끝" : "";
  return (
    <div key={comparison ? comparison.edition + "-" + view : "saved"} className="pane caption-pane">
      <small className="live-input">
        {row.end_ms !== undefined && <span className="caption-time">{captionTimestamp(row.end_ms)}</span>}
        {row.input && <span className="caption-input-label" data-input={row.input}>{inputLabel[row.input]}</span>}
        {!row.finalized && <span className="caption-preview-label">임시 자막</span>}
        <AddTerm row={row} />
        {onCite&&<EditLine sequence={row.sequence}/>}
        {boundary && <span className="caption-range-marker">{boundary}</span>}
        {range?.pickLabel && <button type="button" className="minor caption-range-pick"
          aria-label={`${index + 1}번째 자막을 ${range.pickLabel}로 선택`} onClick={() => range.onPick(row.sequence)}>
          {range.pickLabel}
        </button>}
      </small>
      {row.finalized&&<Star sequence={row.sequence}/>}
      <div className="caption-text">
        {row.speaker && <strong className="caption-speaker">{row.speaker}</strong>}
        {displayOriginal && <p className={`caption-line ${originalClass}${row.finalized ? "" : " live-preview"}`}>
          {translates && view !== "original" && <span className="caption-label">원문</span>}
          <span data-original lang={originalLanguage}>{row.original}</span>
        </p>}
        {displayOriginal && row.recognized && <details className="recognized-text" key={row.sequence}>
          <summary>용어 정리 전</summary>
          <span lang={originalLanguage}>{row.recognized}</span>
        </details>}
        {displayOriginal && row.checkPrevious && <details className="recognized-text boundary-review" key={"compare-" + row.sequence}>
          <summary>겹친 표현 확인 · 앞 발언 #{row.checkPrevious.sequence}</summary>
          <span lang={originalLanguage}>{row.checkPrevious.text}</span>
        </details>}
        {displayTranslation && <p className="caption-line live-translation">
          <span className="caption-label">번역</span>
          {row.translation != null ? <span lang={targetLanguage}>{row.translation}</span>
            : row.translation_error != null ? <span className="error">{row.translation_error}</span>
              : <TranslationSpinner />}
        </p>}
        <ComparedLine sequence={row.sequence} showOriginal={displayOriginal} showTranslation={!translates || view !== "original"} lang={originalLanguage} />
      </div>
      {onCite && <button type="button" className="caption-cite" aria-label={`발언 순번 ${row.sequence} 출처 복사`}
        title="이 자막의 출처 복사" onClick={() => onCite(row.sequence)}>
        <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" strokeWidth="1.8"
          strokeLinecap="round" aria-hidden="true"><path d="m9 15 6-6m-5 7-2 2a4 4 0 0 1-6-6l4-4a4 4 0 0 1 5.5 0m1 8a4 4 0 0 0 5.5 0l4-4a4 4 0 0 0-6-6l-2 2" /></svg>
      </button>}
    </div>
  );
});

type CaptionListContext = { busy: boolean; count: number; view: CaptionView; selectedIndex?: number; liveTarget?: number; sequenceAt?: (index: number) => number | undefined; range?: CaptionRange; onCite?: CiteCaption };

function CaptionItems({ context: _context, ...props }: ListProps<HTMLUListElement> & ContextProp<CaptionListContext>) {
  return <ul {...props} className="live-caption-items" role="list" aria-label="자막" />;
}

function CaptionItem({ item: _item, context, ...props }: ItemProps<Row> & ContextProp<CaptionListContext>) {
  const index = props["data-item-index"];
  return <li {...props} className="live-caption-item" aria-current={index === context.selectedIndex || (context.liveTarget !== undefined && context.liveTarget === context.sequenceAt?.(index)) || undefined}
    data-copy-range={inCaptionRange(index, context.range)}
    aria-posinset={index + 1} aria-setsize={context.count} />;
}

const captionComponents: Components<Row, CaptionListContext, HTMLUListElement> = {
  List: CaptionItems,
  Item: CaptionItem,
  EmptyPlaceholder: ({ context }) => (
    <div className="caption-empty caption-idle"><img src={context.busy ? "/brand/mascot/listening.png" : "/brand/mascot/idle.png"} width="72" height="72" alt="" />
      <p>{context.busy ? "말소리를 기다리는 중…" : "아직 표시할 자막이 없습니다."}</p>
    </div>
  ),
};
const captionKey = (_index: number, row: Row) => row.sequence;
const renderCaption = (index: number, row: Row, context: CaptionListContext) =>
  <CaptionRow row={row} index={index} busy={context.busy} range={context.range} view={context.view} onCite={context.onCite} />;
const LIVE_BOTTOM_THRESHOLD = 24;

function movedAboveResize(previous: { top: number; bottom: number }, viewport: HTMLElement, dragging: boolean) {
  const moved = previous.top - viewport.scrollTop;
  if (moved <= 1) return false;
  if (dragging || viewport.scrollTop <= 0) return true;
  const bottom = viewport.scrollHeight - viewport.clientHeight;
  // WebKit can temporarily clamp the offset by a row while the final height
  // changes by only one pixel. Large jumps and explicit user input still win.
  if (bottom !== previous.bottom && moved <= viewport.clientHeight) return false;
  return moved > Math.abs(bottom - previous.bottom) + 1;
}

// Keep only the SQLite pages intersecting the virtual viewport. Sequence numbers can have gaps.
function useEarlierCaptions(id: string | null | undefined, window: CaptionWindow | undefined, direction: LiveDirection | undefined) {
  const [range, setRange] = useState({ startIndex: 0, endIndex: 0 });
  const [retry, setRetry] = useState(0);
  const reading = useRef(false);
  const nextRead = useRef<(() => Promise<void>) | null>(null);
  const [loaded, setLoaded] = useState<{ id: string; offset: number; rows: Row[] } | null>(null);
  const [error, setError] = useState(false);
  const start = window?.confirmedIndex(range.startIndex) ?? 0;
  const end = Math.min(window?.firstRecent ?? 0, window?.confirmedIndex(range.endIndex + 1) ?? 0);
  const offset = Math.floor(start / captionPageSize) * captionPageSize;
  const requestedEnd = start < end ? Math.ceil(end / captionPageSize) * captionPageSize : 0;
  const revision = window?.historyRevision;
  useEffect(() => {
    let active = true;
    setError(false);
    if (!requestedEnd || !id || !direction) {
      setLoaded(null);
      return;
    }
    nextRead.current = async () => {
      try {
        const requests = [];
        for (let start = offset; start < requestedEnd; start += captionPageSize) {
          requests.push(invoke<SavedSession["captions"]>("live_caption_page", { id, offset: start }));
        }
        const rows = (await Promise.all(requests)).flat().map(row => ({ ...row, direction, finalized: true }));
        if (active) setLoaded({ id, offset, rows });
      } catch {
        if (active) setError(true);
      }
    };
    // A scrollbar drag can cross many pages before the first SQLite read returns.
    async function readViewport() {
      if (reading.current) return;
      reading.current = true;
      try {
        while (nextRead.current) {
          const read = nextRead.current;
          nextRead.current = null;
          await read();
        }
      } finally {
        reading.current = false;
      }
    }
    void readViewport();
    return () => { active = false; nextRead.current = null; };
  }, [id, direction, offset, requestedEnd, revision, retry]);
  return {
    rowAt: (index: number) => loaded && loaded.id === id ? loaded.rows[index - loaded.offset] : undefined,
    setRange, error, retry: () => setRetry(value => value + 1),
  };
}

export function CaptionList({ rows, liveSession, liveWindow, busy = false, selectedIndex, jump, range, searching = false, onCite }: {
  rows: Row[];
  liveWindow?: CaptionWindow;
  liveSession?: { id: string | null; generation: number; finalized: number; visible: boolean };
  busy?: boolean;
  selectedIndex?: number;
  jump?: number;
  range?: CaptionRange;
  searching?: boolean;
  onCite?: CiteCaption;
}) {
  const [preference, setPreference] = useState<CaptionView>("both");
  const follow = liveSession !== undefined;
  const [detachedAt, setDetachedAt] = useState<number | null>(null);
  const newCaptions = liveSession && detachedAt !== null ? Math.max(0, liveSession.finalized - detachedAt) : 0;
  const count = liveWindow?.count ?? rows.length;
  const last = liveWindow ? liveWindow.at(count - 1) : rows.at(-1);
  const direction = last?.direction;
  const bilingual = isBilingual(direction);
  const earlier = useEarlierCaptions(liveSession?.id, liveWindow, direction);
  const liveRowAt = (index: number) => liveWindow?.at(index) ?? earlier.rowAt(liveWindow?.confirmedIndex(index) ?? index);
  const view = bilingual && !searching ? preference : "both";
  const marks = useContext(BookmarkContext);
  const [liveTarget, selectLive] = useState<number>();
  const identity = useRef(liveSession?.id);
  identity.current = liveSession?.id;
  async function moveLive(sequence: number) {
    const id = liveSession?.id;
    if (!id || !liveWindow) return;
    try {
      const rank = await invoke<number>("live_caption_rank", { id, sequence, observed: liveSession.finalized });
      if (identity.current !== id) return;
      readEarlier();
      selectLive(sequence);
      scroller.current?.focus({ preventScroll: true });
      virtualList.current?.scrollToIndex({ index: liveWindow.position(rank), align: "start", behavior: "auto" });
    } catch (e) {
      if (identity.current === id) marks?.fail(String(e));
    }
  }
  const viewControls = !searching && (bilingual || follow) && <div className="caption-view-bar">
    {bilingual && <div className="caption-view-options" role="group" aria-label="자막 표시 방식">
      {(Object.keys(captionViews) as CaptionView[]).map(option => <button type="button" key={option}
        aria-pressed={option === view} onClick={() => setPreference(option)}>{captionViews[option]}</button>)}
    </div>}
    {follow && <MarkMenu latest={liveWindow?.latestConfirmed} jump={sequence => void moveLive(sequence)} />}
  </div>;
  const following = useRef(true);
  const previousScroll = useRef({ top: 0, bottom: 0 });
  const dragUntil = useRef(0);
  const scroller = useRef<HTMLElement | null>(null);
  const virtualList = useRef<VirtuosoHandle>(null);
  const followFrame = useRef<number | undefined>(undefined);
  const latest = busy ? last : undefined;
  const virtualized = follow || rows.length > 24;

  const attachScroller = useCallback((element: HTMLElement | Window | null) => {
    scroller.current = element instanceof HTMLElement ? element : null;
  }, []);

  const resumeFollowing = useCallback(() => {
    selectLive(undefined);
    if (following.current) return;
    following.current = true;
    setDetachedAt(null);
  }, []);

  function readEarlier() {
    const element = scroller.current;
    if (!liveSession || !following.current || !element || element.scrollHeight - element.clientHeight <= LIVE_BOTTOM_THRESHOLD) return;
    following.current = false;
    setDetachedAt(liveSession.finalized);
  }

  const followMeasuredHeight = useCallback(() => {
    const current = scroller.current;
    if (current && current.clientHeight > 0 && current.scrollHeight <= current.clientHeight) {
      resumeFollowing();
    }
    if (!current?.clientHeight || !following.current || followFrame.current !== undefined) return;
    followFrame.current = requestAnimationFrame(() => {
      followFrame.current = undefined;
      const element = scroller.current;
      if (element && element.clientHeight > 0 && following.current) {
        // The browser can update scrollTop before dispatching the drag's scroll event.
        if (movedAboveResize(previousScroll.current, element, performance.now() < dragUntil.current)) return;
        element.scrollTop = element.scrollHeight;
        previousScroll.current = { top: element.scrollTop, bottom: element.scrollHeight - element.clientHeight };
      }
    });
  }, [resumeFollowing]);

  useLayoutEffect(() => {
    resumeFollowing();
    previousScroll.current = { top: 0, bottom: 0 };
  }, [liveSession?.generation, resumeFollowing]);

  useLayoutEffect(() => {
    if (liveSession?.visible) followMeasuredHeight();
  }, [rows, liveWindow, liveSession?.visible, followMeasuredHeight, view]);

  // The input meter and silence hint resize the viewport without changing any rows.
  // Only pin the bottom while following. Never move someone reading older captions.
  useLayoutEffect(() => {
    const element = scroller.current;
    if (!liveSession?.visible || !element) return;
    const observer = new ResizeObserver(followMeasuredHeight);
    observer.observe(element);
    return () => observer.disconnect();
  }, [liveSession?.visible, followMeasuredHeight]);

  useLayoutEffect(() => {
    if (selectedIndex === undefined || follow) return;
    if (virtualized) {
      virtualList.current?.scrollToIndex({ index: selectedIndex, align: "start", behavior: "auto" });
    } else {
      const viewport = scroller.current;
      const row = viewport?.children.item(selectedIndex);
      if (viewport && row) {
        viewport.scrollTop += row.getBoundingClientRect().top - viewport.getBoundingClientRect().top;
      }
    }
  }, [follow, jump, selectedIndex, virtualized, view]);

  useEffect(() => () => {
    if (followFrame.current !== undefined) cancelAnimationFrame(followFrame.current);
    followFrame.current = undefined;
  }, []);

  function trackScroll(event: UIEvent<HTMLDivElement>) {
    const { scrollTop, scrollHeight, clientHeight } = event.currentTarget;
    if (!clientHeight) return;
    const bottom = scrollHeight - clientHeight;
    const previous = previousScroll.current;
    const atBottom = bottom - scrollTop <= LIVE_BOTTOM_THRESHOLD;
    // A new row can increase the height before a scroll to the former bottom is delivered.
    const reachedPreviousBottom = scrollTop > previous.top && previous.bottom - scrollTop <= LIVE_BOTTOM_THRESHOLD;
    if (atBottom || (following.current && reachedPreviousBottom)) {
      resumeFollowing();
      if (!atBottom) followMeasuredHeight();
    } else if (scrollTop < previous.top - 1) {
      if (movedAboveResize(previous, event.currentTarget, performance.now() < dragUntil.current)) readEarlier();
      else followMeasuredHeight();
    }
    previousScroll.current = { top: scrollTop, bottom };
  }

  if (!virtualized) {
    return <>{viewControls}
      <ol className="live-captions live-caption-items" role="list" aria-label="자막" tabIndex={0} ref={attachScroller}>
        {!rows.length && <li className="caption-empty">아직 표시할 자막이 없습니다.</li>}
        {rows.map((row, index) => <li className="live-caption-item" key={row.sequence}
          aria-current={index === selectedIndex || undefined} data-copy-range={inCaptionRange(index, range)}>
          <CaptionRow row={row} index={index} busy={busy} range={range} view={view} onCite={onCite} />
        </li>)}
      </ol>
    </>;
  }
  return (
    <>
      {viewControls}
      {follow && <div className="live-caption-announcement" aria-live={detachedAt === null ? "polite" : "off"}>
        {(view !== "translation" || !latest?.translation) && latest?.original} {view !== "original" && latest?.translation}
      </div>}
      <Virtuoso
        ref={virtualList}
        className="live-captions"
        style={{ height: follow ? undefined : "60vh", outline: undefined }}
        tabIndex={0}
        aria-label="자막 스크롤 영역"
        {...(liveWindow ? { totalCount: count, rangeChanged: earlier.setRange } : { data: rows })}
        components={captionComponents}
        context={{ busy, count, selectedIndex, liveTarget, sequenceAt: index => liveRowAt(index)?.sequence, range, view, onCite }}
        computeItemKey={liveWindow ? (index) => liveRowAt(index)?.sequence ?? `loading-${index}` : captionKey}
        itemContent={liveWindow ? (index, _data, context) => {
          const row = liveRowAt(index);
          return row ? renderCaption(index, row, context) : <div className="caption-page-placeholder" aria-label="이전 자막 불러오는 중" />;
        } : renderCaption}
        defaultItemHeight={104}
        // Only the live follower should pin the bottom. A delayed initial jump in
        // Virtuoso could otherwise overwrite an immediate scroll to an older row.
        initialTopMostItemIndex={follow || selectedIndex === undefined ? undefined : { index: selectedIndex, align: "start" }}
        increaseViewportBy={160}
        scrollerRef={attachScroller}
        onScroll={follow ? trackScroll : undefined}
        onPointerDownCapture={follow ? event => {
          if (event.target === event.currentTarget) dragUntil.current = performance.now() + 250;
        } : undefined}
        onPointerMoveCapture={follow ? event => {
          if (event.buttons === 1) dragUntil.current = performance.now() + 250;
        } : undefined}
        onWheel={follow ? (event) => {
          if (event.deltaY < 0) readEarlier();
        } : undefined}
        onKeyDown={follow ? (event) => {
          if (event.key === "End") {
            event.preventDefault();
            resumeFollowing();
            followMeasuredHeight();
          }
          if (["ArrowUp", "PageUp", "Home"].includes(event.key) || (event.key === " " && event.shiftKey)) {
            readEarlier();
          }
        } : undefined}
        totalListHeightChanged={follow ? followMeasuredHeight : undefined}
      />
      {earlier.error && <p role="alert">이전 자막을 불러오지 못했습니다. <button type="button" className="minor" onClick={earlier.retry}>다시 시도</button></p>}
      {follow && detachedAt !== null && <button type="button" className="minor caption-return-latest"
        aria-label={newCaptions ? `새 자막 ${newCaptions.toLocaleString()}개, 최신 자막으로 이동` : "최신 자막으로 이동"}
        onClick={() => {
          resumeFollowing();
          scroller.current?.focus({ preventScroll: true });
          followMeasuredHeight();
        }}>
        {newCaptions ? `새 자막 ${newCaptions.toLocaleString()}개` : "최신 자막으로"} <span aria-hidden="true">↓</span>
      </button>}
    </>
  );
}

function searchableCaption(value: string) {
  return value.normalize("NFC").replace(/[\s\u0085]+/gu, " ").trim().toLowerCase();
}

type CaptionCopySource = Pick<LibraryItem, "number" | "revision" | "title">;

function formatCaptionCopy(rows: readonly Row[], copySource?: CaptionCopySource) {
  const ordered = rows.filter(row => row.finalized)
    .sort((left, right) => (left.end_ms ?? 0) - (right.end_ms ?? 0) || left.sequence - right.sequence);
  const captions = ordered.map(row => {
    const time = row.end_ms === undefined ? undefined : `[${captionTimestamp(row.end_ms)}]`;
    const source = row.input && inputLabel[row.input];
    const sequence = copySource ? `발언 순번 ${row.sequence}` : undefined;
    const metadata = [time, source, sequence].filter(Boolean).join(" ");
    return [metadata, row.original, row.translation].filter(Boolean).join("\n");
  }).join("\n\n");
  if (!copySource || !captions) return captions;
  return `보관함 ${libraryNumber(copySource.number)}, 버전 ${copySource.revision}\n기록 제목 ${copySource.title}\n\n${captions}`;
}

function useCaptionClipboard(copySource?: CaptionCopySource, snapshot?: readonly Row[]) {
  const copyInProgress = useRef(false);
  const feedbackVersion = useRef(0);
  const [feedback, setFeedback] = useState("");
  const [copying, setCopying] = useState(false);
  const clearFeedback = useCallback(() => {
    feedbackVersion.current++;
    setFeedback("");
  }, []);
  useLayoutEffect(clearFeedback, [clearFeedback, snapshot, copySource]);

  const copyText = useCallback(async (text: string | (() => Promise<string>), message: string) => {
    if (copyInProgress.current) return;
    copyInProgress.current = true;
    clearFeedback();
    const version = feedbackVersion.current;
    setCopying(true);
    try {
      if (typeof text === "function" && navigator.clipboard.write && typeof ClipboardItem !== "undefined") {
        // WebKit requires the clipboard write to begin within the button's user gesture.
        const blob = text().then(value => new Blob([value], { type: "text/plain" }));
        await navigator.clipboard.write([new ClipboardItem({ "text/plain": blob })]);
      } else {
        await navigator.clipboard.writeText(typeof text === "string" ? text : await text());
      }
      if (feedbackVersion.current === version) setFeedback(message);
    } catch {
      if (feedbackVersion.current === version) setFeedback("자막을 복사하지 못했습니다.");
    } finally {
      copyInProgress.current = false;
      setCopying(false);
    }
  }, [clearFeedback]);
  function copy(rows: readonly Row[], message: string) {
    return copyText(formatCaptionCopy(rows, copySource), message);
  }
  return { feedback, copying, clearFeedback, copy, copyText };
}

function rangeLocation(row: Row, index: number) {
  const ordinal = `${(index + 1).toLocaleString()}번째`;
  return row.end_ms === undefined ? ordinal : `${ordinal} (${captionTimestamp(row.end_ms)})`;
}

export function useCaptionInputs(allRows: Row[]) {
  const [inputFilter, setInputFilter] = useState<AudioInput | "all">("all");
  const [wholeRecord, setWholeRecord] = useState(false);
  const changeFilter = useCallback((input: AudioInput | "all") => {
    setInputFilter(input);
    setWholeRecord(false);
  }, []);
  const inputCounts = useMemo(() => {
    const counts = { microphone: 0, system: 0 };
    for (const row of allRows) if (row.input) counts[row.input]++;
    return counts;
  }, [allRows]);
  const rows = useMemo(() => inputFilter === "all" ? allRows : allRows.filter(row => row.input === inputFilter), [allRows, inputFilter]);
  const transferInput = inputFilter === "all" || wholeRecord ? null : inputFilter;
  const transferRows = transferInput ? rows : allRows;
  return { allRows, rows, inputCounts, inputFilter, changeFilter, wholeRecord, setWholeRecord, transferInput, transferRows };
}

type CaptionInputs = ReturnType<typeof useCaptionInputs>;

export function CaptionTransferScope({ inputs, forExport = false }: { inputs: CaptionInputs; forExport?: boolean }) {
  if (inputs.inputFilter === "all") return null;
  const label = forExport ? "복사·내보내기 범위" : "복사 범위";
  return <label className="caption-transfer-scope">{label}
    <select className="caption-input-filter" value={inputs.wholeRecord ? "all" : "filtered"}
      onChange={event => inputs.setWholeRecord(event.target.value === "all")}>
      <option value="filtered">{inputLabel[inputs.inputFilter]} {inputs.rows.length.toLocaleString()}줄</option>
      <option value="all">전체 {inputs.allRows.length.toLocaleString()}줄</option>
    </select>
  </label>;
}

export function SavedCaptionReader({ sessionId,archive, inputs, initialTarget, targetStatusRef, copySource, copyLocked = false, citationRecord }: {
  sessionId:string; archive?:Pick<LibraryItem,"number"|"revision">;
  inputs: CaptionInputs;
  initialTarget?: { query?: string; sequence: number };
  targetStatusRef?: RefObject<HTMLSpanElement | null>;
  copySource?: CaptionCopySource;
  copyLocked?: boolean;
  citationRecord?: Pick<LibraryItem, "number" | "revision">;
}) {
  const marks=useBookmarks(sessionId,true,archive);
  const { allRows, rows, inputCounts, inputFilter, changeFilter } = inputs;
  const statusId = useId();
  const rangeStatusId = useId();
  const composing = useRef(false);
  const rangeToggle = useRef<HTMLButtonElement>(null);
  const rangeCopyButton = useRef<HTMLButtonElement>(null);
  const focusRangeCopy = useRef(false);
  const [input, setInput] = useState(initialTarget?.query ?? "");
  const [query, setQuery] = useState(() => searchableCaption(initialTarget?.query ?? ""));
  const deferredQuery = useDeferredValue(query);
  const [selectedSequence, setSelectedSequence] = useState(initialTarget?.sequence);
  const [jump, setJump] = useState(0);
  const [selectingRange, setSelectingRange] = useState(false);
  const [endpoints, setEndpoints] = useState<{ start: number; end?: number }>();
  const { feedback: copyFeedback, copying, clearFeedback: clearCopyFeedback, copy: copySelection, copyText } = useCaptionClipboard(copySource, rows);
  const cite = useCallback((sequence: number) => {
    if (citationRecord) void copyText(formatLibraryCitation(citationRecord, sequence),
      `발언 순번 ${sequence}의 출처를 복사했습니다.`);
  }, [citationRecord, copyText]);
  const searching = query !== deferredQuery;
  const hasQuery = deferredQuery.length > 0;
  const searchableRows = useMemo(() => hasQuery ? rows.map(row => ({
    original: searchableCaption(row.original),
    speaker: row.speaker ? searchableCaption(row.speaker) : "",
    translation: row.translation ? searchableCaption(row.translation) : "",
  })) : [], [hasQuery, rows]);
  const matches = useMemo(() => {
    const found: number[] = [];
    searchableRows.forEach((row, index) => {
      if (row.original.includes(deferredQuery) || row.translation.includes(deferredQuery) || row.speaker.includes(deferredQuery)) {
        found.push(index);
      }
    });
    return found;
  }, [deferredQuery, searchableRows]);
  const position = selectedSequence === undefined ? 0
    : Math.max(0, matches.findIndex(index => rows[index].sequence === selectedSequence));
  const linkedIndex = !hasQuery && selectedSequence !== undefined
    ? rows.findIndex(row => row.sequence === selectedSequence) : -1;
  const currentIndex = searching ? undefined : linkedIndex >= 0 ? linkedIndex : matches[position];
  const current = currentIndex === undefined ? undefined : rows[currentIndex];
  const canNavigate = !searching && matches.length > 1;
  const startIndex = useMemo(() => endpoints ? rows.findIndex(row => row.sequence === endpoints.start) : -1, [endpoints, rows]);
  const endIndex = useMemo(() => endpoints?.end === undefined ? -1 : rows.findIndex(row => row.sequence === endpoints.end), [endpoints, rows]);
  const hasRange = startIndex >= 0 && endIndex >= 0;
  const from = hasRange ? Math.min(startIndex, endIndex) : startIndex;
  const to = hasRange ? Math.max(startIndex, endIndex) : startIndex;

  useLayoutEffect(() => {
    if (focusRangeCopy.current && hasRange) {
      focusRangeCopy.current = false;
      rangeCopyButton.current?.focus();
    }
  }, [endpoints, hasRange]);

  function pickRange(sequence: number) {
    focusRangeCopy.current = startIndex >= 0;
    setEndpoints(previous => previous && startIndex >= 0 ? { ...previous, end: sequence } : { start: sequence });
    clearCopyFeedback();
  }

  function search(value: string) {
    const next = searchableCaption(value);
    if (next !== query) {
      clearCopyFeedback();
      setQuery(next);
      setSelectedSequence(undefined);
    }
  }

  function move(step: number) {
    if (searching || !matches.length) return;
    clearCopyFeedback();
    const next = (position + step + matches.length) % matches.length;
    setSelectedSequence(rows[matches[next]].sequence);
    setJump(previous => previous + 1);
  }

  return <BookmarkContext.Provider value={marks}>
    {allRows.length > 0 && <div className="caption-search" role="search" aria-label="저장된 자막 검색">
      <input type="search" aria-label="자막 원문 또는 번역 검색" aria-describedby={statusId}
        placeholder={citationRecord?"발언자·원문·번역 검색":"원문 또는 번역 검색"} value={input}
        onChange={event => {
          setInput(event.target.value);
          if (!composing.current) search(event.target.value);
        }}
        onCompositionStart={() => { composing.current = true; }}
        onCompositionEnd={event => {
          composing.current = false;
          setInput(event.currentTarget.value);
          search(event.currentTarget.value);
        }}
        onKeyDown={event => {
          // Some IMEs mark the confirming Enter with the legacy process key code.
          if (event.key === "Enter" && !composing.current && !event.nativeEvent.isComposing && event.nativeEvent.keyCode !== 229) {
            event.preventDefault();
            move(event.shiftKey ? -1 : 1);
          }
        }} />
      {((inputCounts.microphone > 0 && inputCounts.system > 0) || inputFilter !== "all") &&
        <select className="caption-input-filter" aria-label="입력 소리 필터" value={inputFilter}
          onChange={event => {
            changeFilter(event.target.value as AudioInput | "all");
            setEndpoints(undefined);
            setSelectingRange(false);
            setSelectedSequence(undefined);
            clearCopyFeedback();
          }}>
          <option value="all">모든 입력 ({allRows.length})</option>
          <option value="microphone">마이크 ({inputCounts.microphone})</option>
          <option value="system">시스템 소리 ({inputCounts.system})</option>
        </select>}
      <span id={statusId} className="caption-search-status" role="status" ref={targetStatusRef} tabIndex={-1}>
        {searching && query ? "검색 중…" : current ? <>
          {query ? `결과 ${position + 1} / ${matches.length}` : `발언 순번 ${current.sequence}`}
          {current.end_ms !== undefined && <span>{captionTimestamp(current.end_ms)}</span>}
        </> : query ? "일치하는 자막이 없습니다." : ""}
      </span>
      {query && <div className="caption-search-actions">
        <button type="button" className="minor" aria-label="이전 검색 결과" disabled={!canNavigate}
          onClick={() => move(-1)}>이전</button>
        <button type="button" className="minor" aria-label="다음 검색 결과" disabled={!canNavigate}
          onClick={() => move(1)}>다음</button>
      </div>}
      {current && <button type="button" className="minor" aria-disabled={copying || copyLocked || undefined}
        onClick={() => { if (!copyLocked) void copySelection([current], "이 자막을 복사했습니다."); }}>이 자막 복사</button>}
      <MarkMenu rows={allRows} jump={seq=>{
          changeFilter("all");setInput("");setQuery("");setSelectedSequence(seq);
          setSelectingRange(false);setEndpoints(undefined);clearCopyFeedback();setJump(n=>n+1);
          requestAnimationFrame(()=>document.getElementById(statusId)?.focus());
      }}/>
      <button type="button" className="minor caption-range-toggle" aria-pressed={selectingRange} ref={rangeToggle}
        onClick={() => {
          setSelectingRange(!selectingRange);
          setEndpoints(undefined);
          clearCopyFeedback();
        }}>구간 선택</button>
    </div>}
    {selectingRange && <div className="caption-range-toolbar">
      <p id={rangeStatusId} role="status">
        {hasRange ? `${rangeLocation(rows[from], from)} ~ ${rangeLocation(rows[to], to)}, 자막 ${to - from + 1}개`
          : startIndex >= 0 ? `선택한 시작 줄 ${rangeLocation(rows[startIndex], startIndex)}. 끝 줄을 선택하세요.`
          : "복사할 구간의 시작 줄을 선택하세요."}
      </p>
      {startIndex >= 0 && <button type="button" className="minor" onClick={() => {
        setEndpoints(undefined);
        clearCopyFeedback();
        rangeToggle.current?.focus();
      }}>다시 선택</button>}
      <button type="button" className="minor" aria-describedby={rangeStatusId} disabled={!hasRange}
        aria-disabled={copying || copyLocked || undefined} ref={rangeCopyButton}
        onClick={() => {
          if (!copyLocked && !copying) void copySelection(rows.slice(from, to + 1), `자막 ${to - from + 1}개를 복사했습니다.`);
        }}>구간 복사</button>
    </div>}
    <p className="caption-copy-feedback" role="status">{copyFeedback}</p>
    <CaptionList rows={rows} selectedIndex={currentIndex} jump={jump} searching={hasQuery} onCite={citationRecord ? cite : undefined}
      range={selectingRange ? {
        from, to, complete: hasRange,
        pickLabel: hasRange ? undefined : startIndex >= 0 ? "끝 줄" : "시작 줄", onPick: pickRange,
      } : undefined} />
  </BookmarkContext.Provider>;
}

export function LiveCopyCaptions({ id, ready }: { id: string | null; ready: boolean }) {
  const { feedback, copying, copyText } = useCaptionClipboard();
  function copySession() {
    if (!id || copying) return;
    void copyText(async () => {
      const snapshot = await invoke<SavedSession>("open_live_session", { id });
      return formatCaptionCopy(savedCaptionRows(snapshot));
    }, "자막을 복사했습니다.");
  }
  return <div className="live-copy">
    <button type="button" className="minor" disabled={!id || !ready} aria-disabled={copying || undefined}
      onClick={copySession}>전체 자막 복사</button>
    <span role="status">{feedback}</span>
  </div>;
}

export function CopyCaptions({ rows, copySource, archived = false, copyLocked = false, input }: {
  rows: Row[];
  copySource?: CaptionCopySource;
  archived?: boolean;
  copyLocked?: boolean;
  input?: AudioInput | null;
}) {
  const { feedback, copying, copy } = useCaptionClipboard(copySource, archived ? rows : undefined);
  return (
    <div className="live-copy">
      <button type="button" className="minor" disabled={!rows.some(row => row.finalized)}
        aria-disabled={copying || copyLocked || undefined}
        onClick={() => { if (!copyLocked) void copy(rows, "자막을 복사했습니다."); }}>{input ? `${inputLabel[input]} 자막 복사` : "전체 자막 복사"}</button>
      <span role="status">{feedback}</span>
    </div>
  );
}

export type SaveReceipt = LibraryItem & { caption_count: number; caption_version: number | null; finished: boolean };

export function SaveLiveCaptions({ children, visible = true, automatic, id, ready, captionVersion, finished, onSavingChange, onSaved, onOpenSaved, removedLibraryNumbers }: {
  visible?: boolean;
  children?: (controls: React.ReactNode, current: SaveReceipt | null, saving: boolean) => React.ReactNode;
  automatic?: SaveReceipt;
  id: string | null;
  ready: boolean;
  captionVersion: number;
  finished: boolean;
  onSavingChange?: (saving: boolean) => void;
  onSaved: () => void;
  onOpenSaved?: (number: number) => void;
  removedLibraryNumbers: ReadonlySet<number>;
}) {
  const [saving, setSaving] = useState(false);
  const [receipt, setReceipt] = useState<SaveReceipt | null>(null);
  const request = useRef(0);
  const latest = automatic && (!receipt || receipt.number === automatic.number && receipt.revision <= automatic.revision) ? automatic : receipt;
  const [receiptFailed, setReceiptFailed] = useState(false);
  const saved = latest && !receiptFailed && !removedLibraryNumbers.has(latest.number) ? latest : null;
  const [savedAt, setSavedAt] = useState<number>();
  useEffect(() => { if (automatic) setSavedAt(Date.now()); }, [automatic]);
  const contentChanged = saved && (saved.caption_version === null || captionVersion > saved.caption_version);
  const needsUpdate = saved && (contentChanged || (finished && !saved.finished));
  const [error, setError] = useState("");

  // A rename or restore in the library can advance the revision while this view is hidden.
  const deferCheck = finished && !visible;
  const [checking, setChecking] = useState(false);
  useLayoutEffect(() => {
    const version = ++request.current;
    if (deferCheck) return;
    setReceipt(null);
    setError("");
    setReceiptFailed(false);
    setChecking(!!id);
    if (id) void invoke<SaveReceipt | null>("live_save_receipt", { id })
      .then(value => { if (request.current === version) setReceipt(value); })
      .catch(failure => {
        if (request.current !== version) return;
        setReceiptFailed(true);
        setError(String(failure));
      })
      .finally(() => { if (request.current === version) setChecking(false); });
    return () => { request.current++; };
  }, [id, deferCheck]);

  async function save() {
    if (!id || !ready || saving) return;
    const version = ++request.current;
    setSaving(true);
    onSavingChange?.(true);
    setError("");
    try {
      const item = await invoke<SaveReceipt>("save_live_to_library", { id });
      if (request.current === version) { setReceiptFailed(false); setReceipt(item); setSavedAt(Date.now()); }
      onSaved();
    } catch (failure) {
      if (request.current === version) setError(String(failure));
    } finally {
      setSaving(false);
      onSavingChange?.(false);
    }
  }

  const controls = (
    <div className="live-copy">
      <button type="button" className="minor" disabled={!id || !ready || checking || saving || (!!saved && !needsUpdate)} onClick={() => void save()}>
        {saving ? "저장 중…" : needsUpdate ? "최신 내용으로 갱신" : saved ? "저장됨" : "보관함에 저장"}
      </button>
      <span role="status">{saved && `${libraryNumber(saved.number)} · ${saved.caption_count.toLocaleString()}줄 저장됨${contentChanged
        ? " · 이후 자막 변경됨" : needsUpdate ? " · 세션 종료 정보 갱신 필요" : ""}`}</span>
      {saved && savedAt && <span className="model">마지막 저장 {new Date(savedAt).toLocaleTimeString("ko-KR")}</span>}
      {saved && onOpenSaved && <button type="button" className="minor" disabled={saving}
        onClick={() => onOpenSaved(saved.number)}>보관함에서 열기</button>}
      {error && <span role="alert" className="error">{error}</span>}
    </div>
  );
  const current = saved?.finished && !needsUpdate ? saved : null;
  return children ? children(controls, current, saving || checking) : controls;
}

export function LiveCaptionHistory({ onBack, onDeleted, onLibrarySaved, onOpenLibrary, removedLibraryNumbers }: {
  onBack: () => void;
  onDeleted: (id: string) => void;
  onLibrarySaved: () => void;
  onOpenLibrary: (number: number) => void;
  removedLibraryNumbers: ReadonlySet<number>;
}) {
  const [sessions, setSessions] = useState<SessionSummary[]>([]);
  const [session, setSession] = useState<SavedSession | null>(null);
  const [loading, setLoading] = useState(false);
  const [saving, setSaving] = useState(false);
  const [loaded, setLoaded] = useState(false);
  const [more, setMore] = useState(false);
  const [confirm, setConfirm] = useState(false);
  const [error, setError] = useState("");
  async function list(cursor: Cursor | null = null) {
    setLoading(true);
    setError("");
    try {
      const entries = await invoke<SessionSummary[]>("list_live_sessions", { cursor });
      setSessions((previous) => cursor ? [...previous, ...entries] : entries);
      setMore(entries.length === 25);
      setLoaded(true);
    } catch (error) {
      setError(String(error));
    } finally {
      setLoading(false);
    }
  }
  useEffect(() => { void list(); }, []);

  async function open(id: string) {
    inputs.changeFilter("all");
    setLoading(true);
    setError("");
    try {
      setSession(await invoke<SavedSession>("open_live_session", { id, withSpellings: true }));
    } catch (error) {
      setError(String(error));
    } finally {
      setLoading(false);
    }
  }

  async function remove(id: string) {
    setLoading(true);
    setError("");
    try {
      await invoke("delete_live_session", { id });
      onDeleted(id);
      setSessions((previous) => previous.filter((entry) => entry.id !== id));
      setSession(null);
      setConfirm(false);
      await list();
    } catch (error) {
      setError(String(error));
    } finally {
      setLoading(false);
    }
  }

  const rows = useMemo(() => savedCaptionRows(session), [session]);
  const inputs = useCaptionInputs(rows);
  return (
    <section className="caption-history" aria-label="자막 기록">
      <div className="heading">
        <h1>{session ? "저장한 자막" : "자막 기록"}</h1>
        <button className="minor" disabled={loading || saving} onClick={() => {
          if (session) {
            setSession(null);
            setConfirm(false);
            setError("");
          } else {
            onBack();
          }
        }}>{session ? "기록 목록" : "실시간 자막으로 돌아가기"}</button>
      </div>
      {error && <p className="error" role="alert">{error}</p>}
      {loading && <p role="status">잠시만 기다려 주세요…</p>}
      {session ? (
        <>
          <p className="model">
            {new Date(session.created_at).toLocaleString("ko-KR")} · {directionLabels[session.direction]} · {sourceLabel[session.source]}
            {session.engine && ` · ${historyEngineLabel[session.engine]}`}
            {session.whisper_translator && ` · 번역 ${whisperTranslatorLabel[session.whisper_translator]}`}
          </p>
          {(!session.finished_at || session.incomplete) && <p role="status">일부 구간이 처리되기 전에 세션이 중단됐거나 건너뛰었습니다.</p>}
          <div className="live-controls">
            <CaptionTransferScope inputs={inputs} />
            <CopyCaptions rows={inputs.transferRows} input={inputs.transferInput} archived />
            <SaveLiveCaptions key={session.id} id={session.id} ready={rows.length > 0 && !loading && !confirm}
              captionVersion={session.caption_version ?? 0} finished={session.finished_at !== null}
              onSavingChange={setSaving} onSaved={onLibrarySaved} onOpenSaved={!loading && !confirm ? onOpenLibrary : undefined}
              removedLibraryNumbers={removedLibraryNumbers} />
            {confirm ? (
              <>
                <button className="minor" disabled={loading} onClick={() => setConfirm(false)}>취소</button>
                <button className="danger" disabled={loading || saving} onClick={() => void remove(session.id)}>이 기록 삭제 확인</button>
              </>
            ) : <button className="minor" disabled={loading || saving} onClick={() => setConfirm(true)}>이 기록 삭제</button>}
          </div>
          <SavedCaptionReader sessionId={session.id} key={session.id} inputs={inputs} />
        </>
      ) : (
        <>
          {!loading && error && <button className="minor" onClick={() => void list()}>다시 불러오기</button>}
          {loaded && !loading && !error && !sessions.length && (
            <p className="workspace-empty">실시간 자막을 시작하면 확정된 문장이 자막 기록에 자동으로 남습니다.</p>
          )}
          <ul className="records">
            {sessions.map((entry) => (
              <li key={entry.id}>
                <button className="record-open" disabled={loading} onClick={() => void open(entry.id)}>
                  <strong>{new Date(entry.created_at).toLocaleString("ko-KR")}</strong>
                  <span className="record-meta">{directionLabels[entry.direction]} · {sourceLabel[entry.source]}{entry.engine && ` · ${historyEngineLabel[entry.engine]}`}</span>
                </button>
              </li>
            ))}
          </ul>
          {more && <button className="minor" disabled={loading} onClick={() => {
            const { id, created_at } = sessions[sessions.length - 1];
            void list({ id, created_at });
          }}>더 보기</button>}
        </>
      )}
    </section>
  );
}
