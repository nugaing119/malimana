import { draftTitle, priorSummary, sectionNames } from "./document-types.ts";
import type { Entry } from "./MeetingEditor";
import type { LibrarySelection } from "./library";

type Fields = Record<string, unknown>;

function fields(value: unknown): Fields {
  if (!value || typeof value !== "object" || Array.isArray(value)) throw new Error("JSON 객체 형식을 확인하세요.");
  return value as Fields;
}

const encoder = new TextEncoder();
function text(value: unknown, limit: number, optional = false, unit: "bytes" | "characters" = "bytes") {
  if (optional && value === undefined) return "";
  if (typeof value !== "string" || (!optional && !value.trim()) ||
      (unit === "bytes" ? encoder.encode(value).length : Array.from(value).length) > limit)
    throw new Error("제목, 항목 내용, 담당자와 기한의 길이와 형식을 확인하세요.");
  return value.trim();
}

const kinds = new Set(["summary", "decision", "action", "open", "change"]);
export function parseCodexDraft(raw: string, target: LibrarySelection, correction: number, ids: Set<number>) {
  if (raw.length > 2_000_000) throw new Error("초안은 200만 자 이내로 줄여 주세요.");
  const input = raw.trim();
  const block = /^```(?:json)?\s*([\s\S]*?)\s*```$/iu.exec(input);
  let value: unknown;
  try { value = JSON.parse(block?.[1] ?? input); }
  catch { throw new Error("‘보관함용 요청 복사’로 받은 JSON 초안만 붙여 넣으세요."); }
  const data = fields(value);
  if (data.number !== target.number || data.revision !== target.revision)
    throw new Error("보관함 번호나 저장 버전이 다릅니다. 요청에 사용한 기록을 확인하세요.");
  if (data.correction !== null && (data.correction !== correction || correction < 1))
    throw new Error("현재 교정본과 일치하지 않습니다. 최신 교정본으로 다시 요청하세요.");
  if (!Array.isArray(data.entries) || !data.entries.length || data.entries.length > 10000)
    throw new Error("근거가 있는 문서 항목이 필요합니다. 최대 1만 개까지 가능합니다.");
  const {title,document_type,legacy}=draftTitle(text(data.title,240,false,"characters"),data.document_type);
  const entries = data.entries.map((item, i): Entry => {
    const row = fields(item);
    const fail = (message: string): never => { throw new Error((i + 1) + "번 항목의 " + message); };
    if (typeof row.kind !== "string" || !kinds.has(row.kind)) fail("유형이 올바르지 않습니다.");
    const seq = (n: unknown): number =>
      typeof n === "number" && Number.isSafeInteger(n) && n >= 0 && ids.has(n) ? n : fail("근거 순번이 이 자막에 없습니다.");
    const sequence = seq(row.sequence);
    const extra = row.related_sequences === undefined ? [] : row.related_sequences;
    if (!Array.isArray(extra) || extra.length > 8) return fail("추가 근거는 최대 8개입니다.");
    const related = extra.map(seq);
    if (new Set([sequence, ...related]).size !== related.length + 1) fail("근거 순번이 중복됩니다.");
    const content = text(row.text, 32000);
    if (row.section !== undefined && (row.kind !== "summary" || typeof row.section!=="string" || !Object.hasOwn(sectionNames,row.section)))
      return fail("소제목 코드나 항목 구분을 확인하세요.");
    const topic = legacy && row.kind === "summary" && row.section === undefined
      ? priorSummary(document_type!,content)
      : { text:content, ...(row.section===undefined ? {} : {section:row.section as Entry["section"]}) };
    return { kind: row.kind as Entry["kind"], ...topic, sequence, related_sequences: related,
      owner: text(row.owner, 2000, true), due: text(row.due, 2000, true) };
  });
  return { title, ...(document_type ? {document_type} : {}), entries, correction: data.correction as number | null };
}
