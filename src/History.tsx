import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

export type Direction = "ko-en" | "en-ko";
export type TranslationOutput = {
  translation: string;
  elapsed_ms: number;
  model: string;
  model_sha256: string;
  prompt_sha256: string;
  runtime_version: string;
};
export type SavedTranslation = TranslationOutput & {
  id: string;
  source: string;
  direction: Direction;
  corrected: string | null;
  created_at: number;
  updated_at: number;
  revision: number;
};
const date = new Intl.DateTimeFormat("ko-KR", {
  dateStyle: "short",
  timeStyle: "short",
});

export function HistoryPanel({
  onOpen,
  onDelete,
}: {
  onOpen: (entry: SavedTranslation) => void;
  onDelete: (entry: SavedTranslation) => void;
}) {
  const [query, setQuery] = useState("");
  const [cursor, setCursor] = useState<Pick<
    SavedTranslation,
    "created_at" | "id"
  > | null>(null);
  const [rows, setRows] = useState<SavedTranslation[]>([]);
  const [refresh, setRefresh] = useState(0);
  const [loading, setLoading] = useState(true);
  const [hasMore, setHasMore] = useState(false);
  const [error, setError] = useState("");
  const [confirm, setConfirm] = useState<string | null>(null);
  const [deleting, setDeleting] = useState(false);
  useEffect(() => {
    let active = true;
    setLoading(true);
    setError("");
    const timer = setTimeout(() => {
      invoke<SavedTranslation[]>("search_history", { query, cursor })
        .then((page) => {
          if (!active) return;
          setRows((previous) => (cursor ? [...previous, ...page] : page));
          setHasMore(page.length === 25);
        })
        .catch((e) => {
          if (active) setError(String(e));
        })
        .finally(() => {
          if (active) setLoading(false);
        });
    }, 100);
    return () => {
      active = false;
      clearTimeout(timer);
    };
  }, [query, cursor, refresh]);
  async function remove(entry: SavedTranslation) {
    setDeleting(true);
    try {
      await invoke("delete_history", {
        id: entry.id,
        revision: entry.revision,
      });
      setRows((previous) => previous.filter((r) => r.id !== entry.id));
      setConfirm(null);
      setCursor(null);
      setRefresh((n) => n + 1);
      onDelete(entry);
    } catch (e) {
      setError(String(e));
      setConfirm(null);
    } finally {
      setDeleting(false);
    }
  }
  return (
    <section className="history" aria-label="번역 기록">
      <div className="heading">
        <h1>번역 기록</h1>
      </div>
      <label className="search-label" htmlFor="history-query">
        기록 검색
      </label>
      <input
        id="history-query"
        type="search"
        value={query}
        placeholder="원문, 번역문 또는 교정본 검색"
        onChange={(e) => {
          setQuery(e.target.value);
          setCursor(null);
          setRows([]);
          setConfirm(null);
          setHasMore(false);
        }}
      />
      {error && (
        <p role="alert" className="error">
          {error}
          <button
            className="minor"
            onClick={() => {
              setCursor(null);
              setRefresh((n) => n + 1);
            }}
          >
            목록 새로 고침
          </button>
        </p>
      )}
      {!loading && !error && !rows.length && (
        <p>{query ? "일치하는 기록이 없습니다." : "저장한 번역이 없습니다."}</p>
      )}
      <ul className="records">
        {rows.map((entry) => (
          <li key={entry.id}>
            <button
              className="record-open"
              onClick={() => onOpen(entry)}
              disabled={deleting}
            >
              <span className="record-meta">
                {entry.direction === "ko-en"
                  ? "한국어 → 영어"
                  : "영어 → 한국어"}{" "}
                · {date.format(entry.updated_at)}
              </span>
              <strong>{entry.source}</strong>
              <span>{entry.corrected ?? entry.translation}</span>
            </button>
            <div className="record-controls">
              {confirm === entry.id ? (
                <>
                  <span>이 기록을 삭제할까요?</span>
                  <button
                    className="minor"
                    disabled={deleting}
                    onClick={() => setConfirm(null)}
                  >
                    취소
                  </button>
                  <button
                    className="danger"
                    disabled={deleting}
                    onClick={() => void remove(entry)}
                  >
                    삭제 확인
                  </button>
                </>
              ) : (
                <button
                  className="minor"
                  disabled={deleting}
                  onClick={() => setConfirm(entry.id)}
                >
                  삭제
                </button>
              )}
            </div>
          </li>
        ))}
      </ul>
      {loading && <p role="status">기록을 불러오는 중…</p>}
      {hasMore && !loading && (
        <button
          className="minor"
          onClick={() => {
            const last = rows[rows.length - 1];
            if (last) setCursor({ id: last.id, created_at: last.created_at });
          }}
        >
          더 보기
        </button>
      )}
    </section>
  );
}
