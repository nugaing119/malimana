export type GlossaryEvidence = {
  restored?: boolean;
  number: number;
  revision: number;
  sequence: number;
  korean: string;
  english: string;
  alias?: string;
};

type Caption = {
  sequence: number;
  original: string;
  end_ms?: number;
  input?: "microphone" | "system";
  translation?: string | null;
};
type RecordForReview = {
  number: number;
  revision: number;
  captions: readonly Caption[];
};

export type GlossaryCandidate = {
  korean: string;
  english: string;
  aliases: string[];
  caption: Caption;
};

export function glossaryRequest(number: number, revision: number) {
  return `$malimana 용어 후보 검토 · Malimana 보관함 #${number} 버전 ${revision}에서 번역이나 전사에 반복 사용할 기술 용어와 고유명사 후보를 찾아 주세요.
MCP list_shared_library에서 추가 정보 없는 원본 공유인지 확인한 뒤 get_shared_library_item에 {"number":${number},"revision":${revision}}을 전달하거나 함께 제공된 같은 저장본의 자막을 사용하세요.
공유한 버전이 다르거나 교정본 또는 추가 정보가 선택된 경우에는 원본 자막 자료를 요청하세요.
오류의 근거가 되는 발언의 실제 sequence를 적으세요. korean과 english에는 올바른 표기를, aliases에는 그 발언 원문에 독립된 용어로 실제 나온 잘못된 표기만 넣으세요. 번역에서만 잘못된 경우 별칭은 빈 배열입니다.
ITP와 IdP처럼 다른 뜻이 있는 약어와 수치·단위·인명 추정은 제외하세요. 원문에 근거가 없는 후보는 만들지 마세요.
등록할 용어 후보만 최대 20개 제안하고, 다음 형식의 JSON만 반환하세요. 예시의 sequence는 실제 자막 순번으로 바꿔 주세요.
${JSON.stringify({ number, revision, candidates: [{ sequence: 1, korean: "프리필", english: "prefill", aliases: [] }] })}`;
}

export function glossaryCaptionData(source: RecordForReview): string {
  return JSON.stringify(source);
}

function record(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function term(value: unknown): string | undefined {
  if (typeof value !== "string") return;
  const text = value.trim();
  if (!text || [...text].length > 48 || /[|,\u0000-\u001F\u007F-\u009F]/.test(text)) return;
  return text;
}

function fold(text: string) {
  return text.normalize("NFC").toLowerCase();
}

export function parseGlossaryCandidates(text: string, source: RecordForReview): GlossaryCandidate[] {
  let packet: unknown;
  if (text.length > 16000) throw new Error("후보 내용이 너무 깁니다.");
  try {
    packet = JSON.parse(text.trim().replace(/^```(?:json)?\s*\n([\s\S]*?)\n```$/i, "$1"));
  } catch {
    throw new Error("에이전트가 반환한 JSON을 붙여 넣어 주세요.");
  }
  if (!record(packet) || packet.number !== source.number || packet.revision !== source.revision) {
    throw new Error("이 보관함 항목의 번호와 버전에 맞는 후보를 가져와 주세요.");
  }
  if (!Array.isArray(packet.candidates) || !packet.candidates.length || packet.candidates.length > 20) {
    throw new Error("용어 후보를 1개에서 20개까지 입력해 주세요.");
  }
  const captions = new Map(source.captions.map(caption => [caption.sequence, caption]));
  return packet.candidates.map((value: unknown, index) => {
    if (!record(value) || typeof value.sequence !== "number" || !Number.isSafeInteger(value.sequence)) {
      throw new Error(`${index + 1}번 후보의 발언 순번을 확인해 주세요.`);
    }
    const caption = captions.get(value.sequence);
    const korean = term(value.korean);
    const english = term(value.english);
    if (!caption || !korean || !english || !Array.isArray(value.aliases)) {
      throw new Error(`${index + 1}번 후보의 발언과 용어 표기를 확인해 주세요.`);
    }
    const shortCode = (s: string) => /^[A-Za-z]{2,5}$/.test(s);
    if (shortCode(korean) && shortCode(english) && korean !== english) {
      throw new Error(`${index + 1}번 후보의 서로 다른 두 약어는 같은 용어로 자동 교정할 수 없습니다.`);
    }
    const aliases = value.aliases.map((raw: unknown) => {
      const alias = term(raw);
      if (!alias) {
        throw new Error(`${index + 1}번 후보의 별칭 형식을 확인해 주세요.`);
      }
      if (shortCode(alias) && alias !== english && alias !== korean) {
        throw new Error(`${index + 1}번 후보의 짧은 영문 약어는 다른 의미가 있을 수 있어 별칭을 제외하고 다시 확인하세요.`);
      }
      return alias;
    });
    return { korean, english, aliases, caption };
  });
}

function termKey(korean: string, english: string) {
  return JSON.stringify([fold(korean), fold(english)]);
}

export function evidenceForText(text: string, evidence: GlossaryEvidence[] | undefined): GlossaryEvidence[] {
  if (!Array.isArray(evidence)) return [];
  const terms = new Map(text.split("\n").map(line => {
    const [korean = "", english = "", aliases = ""] = line.split("|").map(field => field.trim());
    return [termKey(korean, english), new Set(aliases.split(",").map(alias => fold(alias.trim())))];
  }));
  return evidence.flatMap(item => {
    if (!item || !Number.isSafeInteger(item.number) || !Number.isSafeInteger(item.revision)
      || !Number.isSafeInteger(item.sequence) || typeof item.korean !== "string" || typeof item.english !== "string") return [];
    const { number, revision, sequence, korean, english, alias } = item;
    const aliases = terms.get(termKey(korean, english));
    if (!aliases || (alias !== undefined && (typeof alias !== "string" || !aliases.has(fold(alias))))) return [];
    return [{ number, revision, sequence, korean, english, alias, ...(item.restored ? {restored:true} : {}) }];
  });
}

function evidenceKey(item: Pick<GlossaryEvidence, "korean" | "english" | "alias">) {
  return JSON.stringify([termKey(item.korean, item.english), fold(item.alias ?? "")]);
}

export function addGlossaryCandidates(
  text: string,
  previousEvidence: GlossaryEvidence[] | undefined,
  selected: readonly GlossaryCandidate[],
  source?: Pick<RecordForReview, "number" | "revision">,
) {
  const rows = text ? text.split("\n") : [];
  const evidence = new Map(evidenceForText(text, previousEvidence).map(item => [evidenceKey(item), item]));
  for (const { korean, english, aliases, caption } of selected) {
    const key = termKey(korean, english);
    const index = rows.findIndex(row => {
      const [ko = "", en = ""] = row.split("|").map(value => value.trim());
      return termKey(ko, en) === key;
    });
    const [ko, en, priorAliases = ""] = index < 0
      ? [korean, english]
      : rows[index].split("|").map(value => value.trim());
    const merged = new Map<string, string>();
    for (const value of [...priorAliases.split(",").map(alias => alias.trim()), ...aliases]) {
      if (value && !merged.has(fold(value))) merged.set(fold(value), value);
    }
    const line = [ko, en, merged.size ? [...merged.values()].join(", ") : ""].filter(Boolean).join(" | ");
    if (index < 0) rows.push(line);
    else if (aliases.length) rows[index] = line;
    if (!source) continue;
    const { number, revision } = source;
    for (const alias of aliases.length ? aliases : [undefined]) {
      const item = { number, revision, sequence: caption.sequence, korean: ko, english: en, alias };
      const match = evidenceKey(item);
      if (!evidence.has(match)) evidence.set(match, item);
    }
  }
  return { text: rows.join("\n").trim(), evidence: [...evidence.values()] };
}
