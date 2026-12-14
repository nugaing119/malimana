import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState, type Dispatch } from "react";
import type { AudioInput, LiveDirection, Row } from "./LiveCaptionHistory";

const recentLimit = 300;
export const captionPageSize = 100;
export type CaptionEvent =
  | { kind: "original"; after_speech_ms?: number; input: AudioInput; sequence: number; text: string; end_ms: number }
  | { kind: "preview"; input: AudioInput; sequence: number; text: string; translation?: string }
  | { kind: "discarded"; input: AudioInput; sequence: number }
  | { kind: "translation"; after_speech_ms?: number; sequence: number; text: string }
  | { kind: "translation_unavailable"; sequence: number; message: string };

type Draft = Row & { rank: number; rankAtCount?: number };
type State = {
  recent: (Row & { confirmedAt: number })[];
  latestConfirmed?: number;
  drafts: Partial<Record<AudioInput, Draft>>;
  lastFinal: Partial<Record<AudioInput, number>>;
  finalized: number;
  version: number;
  historyRevision: number;
};

export const emptyCaptions: State = {
  recent: [], drafts: {}, lastFinal: {}, finalized: 0, version: 0, historyRevision: 0,
};

function insertionIndex(rows: Row[], sequence: number) {
  let lo = 0, hi = rows.length;
  while (lo < hi) {
    const mid = Math.floor((lo + hi) / 2);
    if (rows[mid].sequence < sequence) lo = mid + 1;
    else hi = mid;
  }
  return lo;
}

type Action = { kind: "reset" | "clear_drafts" }
  | { kind: "draft_rank"; input: AudioInput; sequence: number; observed: number; rank: number }
  | { kind: "event"; event: CaptionEvent; direction: LiveDirection; receivedAt: number };
export function updateCaptions(state: State, action: Action): State {
  if (action.kind === "reset") return emptyCaptions;
  if (action.kind === "draft_rank") {
    const draft = state.drafts[action.input];
    if (draft?.sequence !== action.sequence || draft.rankAtCount !== action.observed) return state;
    return { ...state, drafts: { ...state.drafts,
      [action.input]: { ...draft, rank: draft.rank + action.rank, rankAtCount: undefined } } };
  }
  if (action.kind !== "event") return { ...state, drafts: {} };
  const { event, direction } = action;
  if (event.kind === "discarded" || event.kind === "preview") {
    const previous = state.drafts[event.input];
    if (event.kind === "discarded" || (!event.text.trim() && !event.translation?.trim())) {
      if (previous?.sequence !== event.sequence) return state;
      return { ...state, drafts: { ...state.drafts, [event.input]: undefined } };
    }
    if (event.sequence <= (state.lastFinal[event.input] ?? -1) || (previous && previous.sequence > event.sequence)) return state;
    const continuing = previous?.sequence === event.sequence;
    const beforeCache = state.finalized > state.recent.length && event.sequence < state.recent[0].sequence;
    const rankAtCount = continuing ? previous.rankAtCount : beforeCache ? state.finalized : undefined;
    const rank = continuing ? previous.rank : beforeCache ? 0 :
      state.finalized - state.recent.length + insertionIndex(state.recent, event.sequence);
    const draft = { rank, rankAtCount, sequence: event.sequence, direction, input: event.input, finalized: false,
      original: event.text, translation: event.translation?.trim() || undefined };
    return { ...state, drafts: { ...state.drafts, [event.input]: draft } };
  }

  const index = insertionIndex(state.recent, event.sequence);
  const version = state.version + 1;
  if (event.kind === "original") {
    const recent = state.recent.slice();
    recent.splice(index, 0, { sequence: event.sequence, original: event.text, end_ms: event.end_ms,
      direction, input: event.input, finalized: true, confirmedAt: action.receivedAt });
    if (recent.length > recentLimit) recent.shift();
    // Rank counts confirmed predecessors, even when the draft outlives the recent cache.
    const drafts = { ...state.drafts };
    for (const input of ["microphone", "system"] as const) {
      const draft = drafts[input];
      if (!draft) continue;
      if (input === event.input && draft.sequence <= event.sequence) delete drafts[input];
      else if (event.sequence < draft.sequence) drafts[input] = { ...draft, rank: draft.rank + 1 };
    }
    return {
      recent, version, finalized: state.finalized + 1, latestConfirmed: event.sequence,
      historyRevision: state.historyRevision + Number(index < captionPageSize && state.recent.length === recentLimit),
      drafts,
      lastFinal: { ...state.lastFinal, [event.input]: Math.max(event.sequence, state.lastFinal[event.input] ?? -1) },
    };
  }
  if (state.recent[index]?.sequence !== event.sequence) {
    return { ...state, version, historyRevision: state.historyRevision + 1 };
  }
  const recent = state.recent.slice();
  recent[index] = event.kind === "translation" ? { ...recent[index], translation: event.text, translation_error: undefined }
    : { ...recent[index], translation: undefined, translation_error: event.message };
  return { ...state, recent, version, historyRevision: state.historyRevision + Number(recent.length === recentLimit && index < captionPageSize) };
}

// Folding affects only visible rows and the small window. Never omit a pending,
// conflicting or explicitly marked caption from the user's view.
function sameSound(a:Row | undefined, b:Row) {
  if (!a || !a.finalized || !b.finalized || !a.input || !b.input || a.input===b.input ||
      a.end_ms===undefined || b.end_ms===undefined || Math.abs(a.end_ms-b.end_ms)>1500 ||
      a.direction!==b.direction || a.translation_error || b.translation_error) return false;
  const clean = (text:string) => text.normalize("NFC").trim().replace(/[.!。！]+$/u,"").replace(/\s+/gu," ");
  if ((a.original.match(/[\p{L}\p{N}]/gu)?.length ?? 0)<5 || clean(a.original)!==clean(b.original)) return false;
  if(a.direction==="ko-ko" || a.direction==="en-en") return true;
  return !!a.translation && !!b.translation && clean(a.translation)===clean(b.translation);
}

export function captionWindow(state: State, folding?: {marks:ReadonlySet<number>}) {
  const drafts = Object.values(state.drafts).filter((draft): draft is Draft => draft !== undefined && draft.rankAtCount === undefined)
    .sort((a, b) => a.sequence - b.sequence);
  const firstRecent = state.finalized - state.recent.length;
  const slots = drafts.map((draft, i) => draft.rank + i);
  const count = state.finalized + drafts.length;
  const confirmedIndex = (index: number) => index - slots.filter(slot => slot < index).length;
  const at = (index: number): Row | undefined => {
    const draft = slots.indexOf(index);
    if (draft >= 0) return drafts[draft];
    const position = confirmedIndex(index) - firstRecent;
    const row = state.recent[position];
    const previous = state.recent[position-1];
    if (folding && row && previous && !folding.marks.has(row.sequence) &&
        sameSound(previous,row) && !sameSound(state.recent[position-2], previous)) {
      return {...row,echoOf:previous.sequence};
    }
    return row;
  };
  const position = (rank:number) => slots.reduce((index,slot)=>slot<=index ? index+1 : index,rank);
  return { count, firstRecent, confirmedIndex, position, at, historyRevision: state.historyRevision, latestConfirmed: state.latestConfirmed };
}

export type CaptionWindow = ReturnType<typeof captionWindow>;

// There are only two inputs. Repeated text revisions of the same draft share one lookup.
export function useDraftRank(id: string | null, input: AudioInput, draft: Draft | undefined,
  dispatch: Dispatch<Action>) {
  const [failed, setFailed] = useState(false);
  const sequence = draft?.sequence;
  const observed = draft?.rankAtCount;
  useEffect(() => {
    setFailed(false);
    if (!id || sequence === undefined || observed === undefined) return;
    let active = true;
    let timer: ReturnType<typeof setTimeout>;
    let delay = 1000;
    const readRank = () => {
      void invoke<number>("live_caption_rank", { id, sequence, observed }).then(rank => {
        if (active) dispatch({ kind: "draft_rank", input, sequence, observed, rank });
      }).catch(() => {
        if (!active) return;
        setFailed(true);
        timer = setTimeout(readRank, delay);
        delay = Math.min(delay * 2, 30000);
      });
    };
    readRank();
    return () => { active = false; clearTimeout(timer); };
  }, [id, input, sequence, observed, dispatch]);
  return failed && observed !== undefined;
}
