import type { DocumentType } from "./document-types";
import type { SavedSession } from "./LiveCaptionHistory";

export type Labels = {folder:string; tags:string[]; favorite:boolean};
export type LibraryItem = {
  document?: {document_type:DocumentType; edition:number} | null;
  labels?:Labels;
  meeting_date?:string;
  number: number;
  title: string;
  created_at: number;
  revision: number;
};

export type LibraryDetails = LibraryItem & { session: SavedSession };
export type LibrarySelection = Pick<LibraryItem, "number" | "revision">;
export type AgentOptions = { correction?: number; speaker_version?: number; bookmarks?: boolean; glossary?: string };
export type AgentSelection = LibrarySelection & { options?: AgentOptions };
export type SharedSelection = LibrarySelection & {
  view?: { id: string; correction: number | null; speaker_version: number | null; bookmarks: boolean; glossary: boolean } | null;
};
export function sharedScopeLabel({ view }: SharedSelection) {
  return [
    view?.correction ? "교정본 " + view.correction : "원본",
    view?.speaker_version && "발언자 이름",
    view?.bookmarks && "중요 표시",
    view?.glossary && "관련 용어",
  ].filter(Boolean).join(" · ");
}
export type LibraryDestination =
  | { panel: "review" | "export" | "share"; revision: number }
  | { panel: "draft"; revision: number; requestId: string };
export type LibraryRequest = { number: number | null; destination?: LibraryDestination };
export type LibraryConnection = "rest" | "mcp";

export type LibraryCaptionCursor = {
  number: number;
  created_at: number;
  end_ms: number;
  sequence: number;
};

export type LibraryCaptionHit = LibraryCaptionCursor & Pick<LibraryItem, "title" | "revision"> & {
  excerpt: string;
  field: "original" | "translation";
};

export function libraryNumber(number: number) {
  return `#${String(number).padStart(4, "0")}`;
}

export type LibraryCitation = { number: number; revision: number; sequence: number; correction?: number };

export function formatLibraryCitation(record: LibrarySelection, sequence: number | "N") {
  return libraryNumber(record.number) + ", 버전 " + record.revision + ", 발언 순번 " + sequence;
}

export function parseLibraryCitation(input: string): LibraryCitation {
  const text = input.trim().replace(/^`([^`\r\n]+)`$/u, "$1");
  const invalid = () => new Error("출처 한 줄을 입력해 주세요. 예를 들어 #0042, 버전 3, 발언 순번 87을 붙여 넣을 수 있습니다.");
  const header = /^(?:보관함[ \t]+)?#(\d+)[ \t]*[,/·]?[ \t]*버전[ \t]+(\d+)[ \t]*[,/·]?[ \t]*(.+)$/u.exec(text);
  if (!header) throw invalid();
  const number = Number(header[1]), revision = Number(header[2]);
  if (![number, revision].every(n => Number.isSafeInteger(n) && n > 0)) throw invalid();

  // Copyable agent references may include a correction and end time.
  // Only the saved revision and actual sequence identify the original caption.
  let sequence: number | undefined, correction: number | undefined;
  let timed = false;
  for (const field of header[3].split(/[ \t]*[,/·][ \t]*/u)) {
    const row = /^(?:발언|자막)[ \t]*순번[ \t]+(\d+)$/u.exec(field);
    const edit = /^(?:교정본|교정[ \t]*차수)[ \t]+(\d+)$/u.exec(field);
    if (row && sequence === undefined) sequence = Number(row[1]);
    else if (edit && correction === undefined) correction = Number(edit[1]);
    else if (!timed && /^(?:(?:종료(?:[ \t]*시각)?|시각)[ \t]+)?\d{2,}:[0-5]\d:[0-5]\d(?:\.\d{1,3})?$/u.test(field)) timed = true;
    else throw invalid();
  }
  if (sequence === undefined || !Number.isSafeInteger(sequence)) throw invalid();
  if (correction !== undefined && (!Number.isSafeInteger(correction) || correction < 1)) throw invalid();
  return correction === undefined ? { number, revision, sequence } : { number, revision, sequence, correction };
}

// The choice names the latest correction, not an arbitrary refinement number.
export function captionSource(choice:string,head:number) {
  if(choice==="corrected")return {correction:head,refinement:undefined};
  return {correction:undefined,refinement:Number(choice)||undefined};
}

export type Participant = {id:string;name:string;role:string;organization:string};
export type Roster = {version:number; people:Participant[]; assignments:Record<number,string>};
export function personLabel(person:Participant) {
  const details=[person.role,person.organization].filter(Boolean).join(" · ");
  return details?person.name+" ("+details+")":person.name;
}
