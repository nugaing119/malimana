import { Channel, invoke } from "@tauri-apps/api/core";
import { useEffect, useRef, useState } from "react";
import { libraryNumber, type LibrarySelection } from "./library";
import { archivePreferences, archivePreferencesKey, type ArchivePreferences } from "./archive-preferences";
import "./meeting-tools.css";

function preferences(): ArchivePreferences {
  try {
    return archivePreferences(localStorage.getItem(archivePreferencesKey) ?? "{}");
  } catch {
    return { saveOnStop: false };
  }
}
type Job = LibrarySelection & {
  edition?: number;
  id: string;
  running: boolean;
  message: string;
};

export function useMeetings() {
  const [prefs, setPrefs] = useState(preferences);
  const [storageError, setStorageError] = useState(false);
  const [job, setJob] = useState<Job>();
  const active = useRef<string | null>(null);
  function update(change: Partial<ArchivePreferences>) {
    const next = { ...prefs, ...change };
    setPrefs(next);
    try {
      localStorage.setItem(archivePreferencesKey, JSON.stringify(next));
      setStorageError(false);
    } catch {
      setStorageError(true);
    }
  }
  async function refine({ number, revision }: LibrarySelection, glossaryText: string) {
    if (active.current) return;
    const id = crypto.getRandomValues(new Uint32Array(4)).join("-");
    active.current = id;
    const status = (message: string, running = true, edition?: number) => {
      if (active.current === id) setJob({ id, number, revision, running, message, edition });
    };
    status("정밀 번역 준비 중…");
    const progress = new Channel<[number, number]>();
    progress.onmessage = ([step, total]) => status(`정밀 번역 중 · ${step} / ${total}`);
    try {
      const saved = await invoke<{ edition: number }>("refine_captions", {
        number, revision, glossaryText, jobId: id, progress,
      });
      status(`정밀 번역 ${saved.edition} 저장 완료`, false, saved.edition);
    } catch (error) {
      status(String(error), false);
    } finally {
      active.current = null;
    }
  }
  async function cancel() {
    const id = active.current;
    if (!id) return;
    try {
      await invoke("cancel_caption_job", { jobId: id });
    } catch (err) {
      setJob((last) => (last?.id === id && last.running ? { ...last, message: String(err) } : last));
    }
  }
  return { prefs, update, storageError, job, refine, cancel };
}
export type Meetings = ReturnType<typeof useMeetings>;

export function MeetingOptions({ meetings }: { meetings: Meetings }) {
  const { prefs, update, storageError } = meetings;
  return (
    <div className="meeting-options">
      <label>
        <input type="checkbox" checked={prefs.saveOnStop} onChange={e => update({ saveOnStop: e.target.checked })} />{" "}
        종료할 때 보관함에 저장
      </label>
      <p>{prefs.saveOnStop
        ? "자막을 중지하면 마지막 번역까지 보관함에 한 번 저장합니다."
        : "확정 자막은 이 Mac의 자막 기록에 남습니다. 보관함에는 직접 저장하세요."}</p>
      {storageError && <p role="alert">설정은 이번 실행에만 적용됩니다.</p>}
    </div>
  );
}

export function JobStatus({ meetings, onOpen }: { meetings: Meetings; onOpen?: (number: number) => void }) {
  const { job } = meetings;
  if (!job) return null;
  return (
    <div className="meeting-status">
      <span role="status">
        {libraryNumber(job.number)} · {job.message}
      </span>
      {job.running ? (
        <button className="minor" onClick={() => void meetings.cancel()}>
          번역 취소
        </button>
      ) : (
        onOpen && (
          <button className="minor" onClick={() => onOpen(job.number)}>
            기록 열기
          </button>
        )
      )}
    </div>
  );
}

export function Recovery({
  visible,
  onOpen,
  onSaved,
}: {
  visible: boolean;
  onOpen: (number: number) => void;
  onSaved: () => void;
}) {
  const [pending, setPending] = useState<{ id: string; created_at: number }[]>([]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  useEffect(() => {
    let active = true;
    void invoke<typeof pending>("unfinished_sessions")
      .then((rows) => {
        if (active) setPending(rows);
      })
      .catch((err) => {
        if (active) setError(String(err));
      });
    return () => {
      active = false;
    };
  }, []);
  const row = pending[0];
  if (!visible || (!row && !error)) return null;
  const dismiss = () => {
    setError("");
    setPending((list) => list.slice(1));
  };
  async function recover() {
    setBusy(true);
    try {
      const result = await invoke<LibrarySelection>("recover_session", { id: row.id });
      dismiss();
      onSaved();
      onOpen(result.number);
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  }
  return (
    <aside className="meeting-status recovery">
      {row && (
        <span>
          {new Date(row.created_at).toLocaleString("ko-KR")} · 중단된 자막 {pending.length}건
        </span>
      )}
      {error && <span role="alert">{error}</span>}
      {row && (
        <button className="primary" disabled={busy} onClick={() => void recover()}>
          보관함에 복구
        </button>
      )}
      <button className="minor" disabled={busy} onClick={dismiss}>
        닫기
      </button>
    </aside>
  );
}

export function VersionPanel() {
  const [version, setVersion] = useState("");
  const [message, setMessage] = useState("");
  const [checking, setChecking] = useState(false);
  useEffect(() => {
    void invoke<string>("app_version")
      .then(setVersion)
      .catch((err) => setMessage(String(err)));
  }, []);
  async function check() {
    setChecking(true);
    try {
      const next = await invoke<string | null>("compare_update_zip");
      if (!next) return;
      const order = next.localeCompare(version, "en", { numeric: true });
      setMessage(
        order > 0
          ? `새 버전 ${next} · 먼저 아래에서 백업하고 현재 앱을 종료한 뒤 교체하세요.`
          : order === 0
            ? "선택한 ZIP은 같은 버전입니다."
            : `선택한 ZIP(${next})이 더 오래됐습니다.`,
      );
    } catch (err) {
      setMessage(String(err));
    } finally {
      setChecking(false);
    }
  }
  return (
    <>
      <h2>Malimana {version}</h2>
      <p>받은 시험판 ZIP과 현재 앱 버전을 비교합니다. 출처와 체크섬은 따로 확인하세요.</p>
      <button disabled={!version || checking} className="minor" onClick={() => void check()}>
        업데이트 ZIP 확인
      </button>
      <p className="model" role="status">
        {message}
      </p>
    </>
  );
}
