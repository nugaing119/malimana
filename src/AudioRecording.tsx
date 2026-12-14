import { invoke } from "@tauri-apps/api/core";
import { useState } from "react";
import type { CaptionPhase } from "./useCaptionOverlay";

type AudioFolder = { token: string; displayPath: string };

export type AudioEvent =
  | { kind: "audio_save_pending" }
  | { kind: "audio_saved"; path: string; partial: boolean }
  | { kind: "audio_save_failed"; message: string };

// Each folder token is valid for just one start. Never persist it with caption preferences.
export function useAudioRecording(phase: CaptionPhase) {
  const [choice, setChoice] = useState<AudioFolder | null>(null);
  const [picking, setPicking] = useState(false);
  const [result, setResult] = useState<AudioEvent>();
  const [error, setError] = useState("");

  async function select() {
    setError("");
    if (choice) {
      setChoice(null);
      return;
    }
    setPicking(true);
    try {
      setChoice(await invoke<AudioFolder | null>("pick_audio_folder"));
    } catch (failure) {
      setError(String(failure));
    } finally {
      setPicking(false);
    }
  }

  const pending = result?.kind === "audio_save_pending";
  const status = phase === "capturing" ? "녹음 중"
    : phase === "paused" || phase === "pausing" ? "녹음 일시정지"
    : phase === "stopping" ? "녹음 마무리 중" : "녹음 준비";
  return {
    picking,
    token: choice?.token ?? null,
    status: choice && !result && phase !== "idle" ? status : "",
    begin() { setError(""); if (!pending) setResult(undefined); },
    finish() { setChoice(null); },
    receive: setResult,
    option: <label className="hint-mode record-option">
      <input id="live-record" type="checkbox" disabled={picking || pending} checked={!!choice} onChange={() => void select()} />
      이번 자막 녹음 (M4A)
      <small>{choice ? choice.displayPath : "켜면 저장 폴더를 선택합니다. 녹음 파일은 직접 관리하세요."}</small>
    </label>,
    receipt: <>
      {pending && <p role="status">이전 녹음을 저장 중입니다. 자막은 계속 사용할 수 있습니다.</p>}
      {result?.kind === "audio_saved" && <div className="audio-receipt" role="status">
        <strong>{result.partial ? "녹음 일부 누락 가능" : "녹음 저장 완료"}</strong>
        <span title={result.path}>{result.path.split("/").pop()}</span>
        <button className="minor" onClick={() => void invoke("reveal_last_audio").catch(e => setError(String(e)))}>Finder에서 보기</button>
        <CopyAudioPath key={result.path} path={result.path} />
      </div>}
      {result?.kind === "audio_save_failed" && <p className="error" role="alert">{result.message}</p>}
      {error && <p className="error" role="alert">{error}</p>}
    </>,
  };
}

function CopyAudioPath({ path }: { path: string }) {
  const [label, setLabel] = useState("경로 복사");
  return <button className="minor" onClick={async () => {
    try {
      await navigator.clipboard.writeText(path);
      setLabel("경로 복사됨");
    } catch { setLabel("복사 실패 · 다시 시도"); }
  }}>{label}</button>;
}
