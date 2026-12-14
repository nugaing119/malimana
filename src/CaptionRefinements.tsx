import { invoke } from "@tauri-apps/api/core";
import { createContext, useContext, useEffect, useState } from "react";
import type { LibraryDetails, LibrarySelection } from "./library";
import type { useMeetingGlossary } from "./useMeetingGlossary";
import { JobStatus, type Meetings } from "./MeetingTools";
import { captionTimestamp } from "./LiveCaptionHistory";

type Edition = {
  edition: number;
  model: string;
  created_at: number;
  source_revision: number;
  review_count: number;
  corrected_count: number;
};
type Line = { sequence: number; corrected: string | null; translation: string | null; warning: string | null };
export type Comparison = LibrarySelection & { edition: number; lines: Map<number, Line> };
export const ComparisonContext = createContext<Comparison | null>(null);

export function ComparedLine({
  sequence,
  showOriginal,
  showTranslation,
  lang,
}: {
  sequence: number;
  showOriginal: boolean;
  showTranslation: boolean;
  lang: string;
}) {
  const selected = useContext(ComparisonContext);
  const row = selected?.lines.get(sequence);
  if (!row || !selected) return null;
  return (
    <div className="caption-comparison">
      {showOriginal && row.corrected && (
        <p className="caption-line live-original">
          <span className="caption-label">교정</span>
          <span lang={lang}>{row.corrected}</span>
        </p>
      )}
      {showTranslation && (
        <p className="caption-line live-translation">
          <span className="caption-label">정밀 {selected.edition}</span>
          <span lang={lang === "ko" ? "en" : "ko"}>{row.translation ?? "기존 자막을 확인하세요."}</span>
        </p>
      )}
      {showTranslation && row.warning && <small className="quality-warning">{row.warning}</small>}
    </div>
  );
}

export function CaptionRefinements({
  details,
  meetings,
  vocabulary,
  blocked,
  onChange,
}: {
  details: LibraryDetails;
  meetings: Meetings;
  vocabulary: ReturnType<typeof useMeetingGlossary>;
  blocked: boolean;
  onChange: (next: Comparison | null) => void;
}) {
  const { number, revision, session } = details;
  const [editions, setEditions] = useState<Edition[]>([]);
  const [edition, setEdition] = useState(0);
  const [loaded, setLoaded] = useState<Comparison | null>(null);
  const [error, setError] = useState("");
  const [copied, setCopied] = useState("");
  const glossaries = vocabulary.value;
  const glossary = glossaries.glossaries.find((g) => g.id === glossaries.selected);
  const { job } = meetings;
  const own = job?.number === number && job.revision === revision;
  const result = own ? job.edition : undefined;
  const metadata = editions.find((e) => e.edition === edition);

  useEffect(() => {
    let current = true;
    if (!session.finished_at) return;
    void invoke<Edition[]>("caption_refinements", { number, revision })
      .then((list) => {
        if (!current) return;
        setEditions(list);
        if (result && list.some((e) => e.edition === result)) setEdition(result);
      })
      .catch((err) => {
        if (current) setError(String(err));
      });
    return () => {
      current = false;
    };
  }, [number, revision, session.finished_at, result]);

  useEffect(() => {
    let current = true;
    onChange(null);
    setLoaded(null);
    setCopied("");
    if (!edition) return;
    void invoke<Line[]>("refined_caption_lines", { number, revision, edition })
      .then((rows) => {
        if (!current) return;
        const next = { number, revision, edition, lines: new Map(rows.map((row) => [row.sequence, row])) };
        setLoaded(next);
        onChange(next);
        setError("");
      })
      .catch((err) => {
        if (current) setError(String(err));
      });
    return () => {
      current = false;
    };
  }, [number, revision, edition, onChange]);

  async function copy() {
    if (!loaded) return;
    const text = session.captions
      .map((row) => {
        const line = loaded.lines.get(row.sequence);
        return [
          `[${captionTimestamp(row.end_ms ?? 0)}] ${line?.corrected ?? row.original}`,
          line?.translation ?? (row.translation ? `[기존 번역] ${row.translation}` : "[정밀 번역 없음]"),
          line?.warning && `[${line.warning}]`,
        ]
          .filter(Boolean)
          .join("\n");
      })
      .join("\n\n");
    try {
      await navigator.clipboard.writeText(text);
      setCopied("정밀본 전체를 복사했습니다.");
    } catch {
      setCopied("복사하지 못했습니다. 클립보드 권한을 확인하세요.");
    }
  }

  return (
    <section className="library-tool-panel refinement-panel">
      <h2>정밀 번역</h2>
      {own && <JobStatus meetings={meetings} />}
      {!session.finished_at ? (
        <p className="model">자막을 중지하고 보관함을 갱신하세요.</p>
      ) : (
        <>
          <p className="model">
            전체 기록 · {session.direction.startsWith("ko") ? "한국어 → 영어" : "영어 → 한국어"}
            <br />
            로컬 Qwen으로 새 버전을 만듭니다.
          </p>
          <label>
            이 회의 용어집
            <select
              value={glossary?.id ?? ""}
              onChange={(e) => void vocabulary.select(e.target.value)}
              disabled={blocked || job?.running || !vocabulary.ready || vocabulary.saving}
            >
              <option value="">사용 안 함</option>
              {glossaries.glossaries.map((g) => (
                <option key={g.id} value={g.id}>
                  {g.name}
                </option>
              ))}
            </select>
          </label>
          <p className="model">
            {vocabulary.missing
              ? "이 Mac에 연결된 용어집이 없습니다. 다시 선택하세요."
              : vocabulary.pinned
                ? "이 회의의 교정과 정밀 번역에 사용합니다."
                : "기본 용어집을 따릅니다."}
          </p>
          {vocabulary.pinned && (
            <button
              className="minor"
              disabled={blocked || job?.running || vocabulary.saving}
              onClick={() => void vocabulary.select(null)}
            >
              기본값 따르기
            </button>
          )}
          {vocabulary.error && (
            <div className="error" role="alert">
              {vocabulary.error}
              <button className="minor" onClick={vocabulary.reload}>
                다시 읽기
              </button>
            </div>
          )}
          <button
            className="minor"
            disabled={blocked || job?.running || !vocabulary.ready || vocabulary.saving}
            onClick={() => void meetings.refine(details, glossary?.text ?? "")}
          >
            {editions.length ? "새 정밀본 만들기" : "정밀 번역 시작"}
          </button>
          {blocked && <p className="model">실시간 자막이나 편집을 마친 뒤 실행하세요.</p>}
          {!!editions.length && (
            <>
              <label>
                자막 비교
                <select value={edition} onChange={(event) => setEdition(Number(event.target.value))}>
                  <option value={0}>기존 자막만</option>
                  {editions.map((e) => (
                    <option key={e.edition} value={e.edition}>
                      정밀 {e.edition} · {new Date(e.created_at).toLocaleString("ko-KR")}
                    </option>
                  ))}
                </select>
              </label>
              {metadata && (
                <p className="model">
                  원본 버전 {metadata.source_revision} · {metadata.model}
                  <br />
                  교정 {metadata.corrected_count}줄 · 확인 필요{" "}
                  {loaded?.edition === edition
                    ? [...loaded.lines.values()].filter((row) => row.warning).length
                    : metadata.review_count}
                  줄
                </p>
              )}
              {loaded && (
                <>
                  <button className="minor" onClick={() => void copy()}>
                    정밀본 전체 복사
                  </button>
                  <p className="model">정밀본 파일은 ‘문서 내보내기’에서 자막 버전을 선택하세요.</p>
                  {copied && <small role="status">{copied}</small>}
                </>
              )}
            </>
          )}
        </>
      )}
      {error && (
        <p className="error" role="alert">
          {error}
        </p>
      )}
    </section>
  );
}
