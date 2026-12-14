export const documentNames = { meeting:"회의록", education:"교육 노트", lecture:"강연 노트" } as const;
export type DocumentType = keyof typeof documentNames;
export const sectionNames = {
  goal:"학습 목표", concept:"핵심 개념", practice:"실습", result:"결과 확인",
  thesis:"핵심 주장", case:"주요 사례", limit:"사례의 한계", insight:"시사점", qa:"질의응답",
} as const;
export type NoteSection = keyof typeof sectionNames;
export const sections: Record<DocumentType, NoteSection[]> = {
  meeting:[],
  education:["goal", "concept", "practice", "result", "qa"],
  lecture:["thesis", "case", "limit", "insight", "qa"],
};

export function isSection(type:DocumentType, value:unknown): value is NoteSection {
  return typeof value === "string" && sections[type].includes(value as NoteSection);
}

export function documentName(body?: {document_type?:DocumentType}) {
  return documentNames[body?.document_type ?? "meeting"];
}

export function entryNames(type: DocumentType) {
  return {
    summary:type === "meeting" ? "요약" : type === "education" ? "학습 내용" : "강연 내용",
    decision:"결정 사항", action:type === "education" ? "복습 과제" : "할 일",
    open:type === "meeting" ? "미결 사항" : "남은 질문", change:"변경 사항",
  };
}

// Only the import preview recognizes headings from the 0.1.27 Skill.
// Saved documents and explicitly typed drafts never infer a type from prose.
function stripLabel(text:string, label:string) {
  if (!text.startsWith(label)) return;
  const tail=text.slice(label.length);
  if (!/^(?:\s|[·:|]|[—–-]\s)/u.test(tail)) return;
  // "-3°C" and "--flag" are content, not dash-separated headings.
  return tail.trimStart().replace(/^(?:[·:|]\s*|[—–-]\s+)/u,"").trim();
}

export function draftTitle(title:string, value:unknown) {
  if (value !== undefined) {
    if (typeof value !== "string" || !Object.hasOwn(documentNames,value))
      throw new Error("문서 유형은 meeting, education, lecture 중 하나여야 합니다.");
    return {title,document_type:value as DocumentType,legacy:false};
  }
  for(const type of ["education","lecture"] as const) {
    const subject=stripLabel(title,documentNames[type]);
    if(subject) return {title:subject,document_type:type,legacy:true};
  }
  return {title,document_type:undefined,legacy:false};
}

const priorSections: [string,NoteSection][] = [
  ["사례 속 결정","case"],["사례 관측","case"],["사례의 한계","limit"],["가정에 따른 계산","case"],
  ["청중 질의응답","qa"],["연사가 남긴 질문","insight"],["실습 데이터","practice"],
  ["사례","case"],
  ...(Object.keys(sectionNames) as NoteSection[]).map((s):[string,NoteSection]=>[sectionNames[s],s]),
];

export function priorSummary(type: DocumentType, text: string) {
  for (const [name, section] of priorSections) {
    if (!isSection(type,section)) continue;
    const content=stripLabel(text,name);
    // Retain more specific wording when an older heading carries extra context.
    if (content) return {section, text:name===sectionNames[section]?content:text};
  }
  return {text};
}
