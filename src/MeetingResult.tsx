import { invoke } from "@tauri-apps/api/core";
import { lazy, Suspense, useEffect, useState } from "react";
import { captionTimestamp, type SaveReceipt } from "./LiveCaptionHistory";
import type { Meetings } from "./MeetingTools";
import { libraryNumber, type LibraryDestination } from "./library";
import "./meeting-result.css";

const PostStopDraft = lazy(()=>import("./PostStopDraft"));

type Summary = {
  duration_ms: number;
  captions: number;
  bilingual: boolean;
  failed: number;
  missing: number;
  failed_times: number[];
  missing_times: number[];
  repeated: number;
  cross_input: number;
  incomplete: boolean;
};

export type SkipNotices = { count: number; recent: number[] };

type Props = {
  active: boolean;
  id: string;
  durationMs: number;
  marks?: number;
  skips: SkipNotices;
  meetings: Meetings;
  saved: SaveReceipt | null;
  saving: boolean;
  onOpen: (number: number, destination?: LibraryDestination) => void;
};

function TimeExamples({ label, count, times }: { label: string; count: number; times: number[] }) {
  if (!count) return null;
  return (
    <p>
      {label} · {times.map(captionTimestamp).join(" · ")}
      {count > times.length ? " 외 " + (count - times.length) + "줄" : ""}
    </p>
  );
}

export function MeetingResult({ active, id, durationMs, marks, skips, meetings, saved, saving, onOpen }: Props) {
  const [summary, setSummary] = useState<Summary>();
  const [error, setError] = useState("");
  const [attempt, retry] = useState(0);
  const [expanded, expand] = useState(true);
  useEffect(() => {
    let active = true;
    setError("");
    invoke<Summary>("finished_caption_summary", { id })
      .then((data) => {
        if (active) setSummary(data);
      })
      .catch((e) => {
        if (active) setError(String(e));
      });
    return () => {
      active = false;
    };
  }, [id, attempt]);
  const job = meetings.job;
  const busy = saving || !!job?.running;
  function open(panel: Exclude<LibraryDestination["panel"],"draft">) {
    if (saved && !busy) onOpen(saved.number, { revision: saved.revision, panel });
  }
  return (
    <section className="meeting-result" aria-labelledby="meeting-result-heading">
      <header>
        <h2 id="meeting-result-heading">회의 종료</h2>
        {summary && (
          <div className="result-totals" role="status">
            <span title="시작부터 종료까지, 일시정지 포함">
              총 {captionTimestamp(Math.min(summary.duration_ms, durationMs))}
            </span>
            <span>자막 {summary.captions.toLocaleString()}줄</span>
            <span className="important-tag">★ 중요 {marks?.toLocaleString() ?? "…"}</span>
          </div>
        )}
        <button
          className="minor result-toggle"
          aria-expanded={expanded}
          aria-controls="meeting-result-body"
          onClick={() => expand(!expanded)}
        >
          {expanded ? "결과 접기" : "결과 보기"}
        </button>
      </header>
      <div id="meeting-result-body" hidden={!expanded}>
        {error ? (
          <p className="error" role="alert">
            결과 조회 실패 · {error}{" "}
            <button className="minor" onClick={() => retry((n) => n + 1)}>
              다시 확인
            </button>
          </p>
        ) : !summary ? (
          <p role="status">종료한 자막을 확인하는 중…</p>
        ) : (
          <div className="result-quality" aria-label="종료 시점의 원본 자막">
            <span>원본 기준</span>
            {summary.bilingual ? (
              <>
                <span data-warning={summary.failed > 0}>번역 실패 {summary.failed}줄</span>
                <span data-warning={summary.missing > 0}>번역 누락 {summary.missing}줄</span>
              </>
            ) : (
              <span>같은 언어 전사</span>
            )}
            <span data-warning={summary.repeated > 0}>
              반복 의심 {summary.repeated}줄
              {summary.cross_input > 0 && " (두 입력 겹침 " + summary.cross_input + "줄)"}
            </span>
          </div>
        )}
        {skips.count > 0 || summary?.missing || summary?.failed ? (
          <details className="result-skips">
            <summary>{skips.count ? "건너뜀 알림 " + skips.count + "회 · " : ""}점검 시각 보기</summary>
            {summary && (
              <>
                <TimeExamples label="번역 실패" times={summary.failed_times} count={summary.failed} />
                <TimeExamples label="번역 누락" times={summary.missing_times} count={summary.missing} />
              </>
            )}
            {skips.count > 0 && (
              <>
                <p>최근 건너뜀 알림 · {skips.recent.map(captionTimestamp).join(" · ")}</p>
                <p>일부 음성이 누락됐을 수 있습니다. 알림 시각만 기록되며 실제 누락 길이는 알 수 없습니다.</p>
              </>
            )}
          </details>
        ) : null}
        {!skips.count && summary?.incomplete && (
          <p className="quality-warning">중단으로 일부 구간이 누락됐을 수 있습니다.</p>
        )}
        <div className="result-actions">
          {saved ? (
            <>
              <span className="result-saved">보관함 {libraryNumber(saved.number)} 저장 완료</span>
              <button className="minor" disabled={busy} onClick={() => open("review")}>
                자막 점검
              </button>
              <button className="minor" disabled={busy} onClick={() => open("share")}>
                에이전트 공유
              </button>
              <button className="minor" disabled={busy} onClick={() => open("export")}>
                문서 내보내기
              </button>
            </>
          ) : (
            <span>
              {saving
                ? "보관함 저장 중…"
                : "최종 자막을 보관함에 저장하면 자막 점검, 에이전트 공유와 문서 내보내기를 할 수 있습니다."}
            </span>
          )}
        </div>
        {saved && <Suspense fallback={<p role="status">문서 작성 준비 중…</p>}>
          <PostStopDraft key={saved.number + ":" + saved.revision} target={saved}
            active={active && expanded} blocked={busy}
            manage={record=>onOpen(record.number,{revision:record.revision,panel:"share"})}
            review={requestId=>onOpen(saved.number,{revision:saved.revision,panel:"draft", requestId})} />
        </Suspense>}
      </div>
    </section>
  );
}
