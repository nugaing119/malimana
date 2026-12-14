import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useRef, useState } from "react";

export type CaptionModelId = "whisper_small" | "medium" | "whisper_turbo_fp16" | "whisper_turbo_q5" | "cohere_transcribe_2";
export type TranslationModelId = "qwen_2b" | "qwen_4b";
type ModelId = CaptionModelId | TranslationModelId;
type Job = { model: ModelId } & (
  | { phase: "downloading"; received: number; total: number }
  | { phase: "verifying" | "installed" | "cancelled" }
  | { phase: "failed"; message: string }
);
type Status = {
  managed: ModelId[];
  models: { model: ModelId; installed: boolean; installedBytes: number | null; runtimeReady: boolean }[];
  job: Job | null;
};

export function useModelInstall(visible: boolean) {
  const [status, setStatus] = useState<Status | null>(null);
  const [removed, setRemoved] = useState(0);
  const [error, setError] = useState("");
  const [statusFailed, setStatusFailed] = useState(false);
  const [changing, setChanging] = useState(false);
  const latest = useRef(0);
  const refresh = useCallback(async () => {
    const request = ++latest.current;
    try {
      const next = await invoke<Status>("model_install_status");
      if (request === latest.current) {
        setStatus(next);
        setStatusFailed(false);
      }
    } catch {
      if (request === latest.current) setStatusFailed(true);
    }
  }, []);
  const job = status?.job;
  const active = job?.phase === "downloading" || job?.phase === "verifying";

  useEffect(() => {
    if (!visible && !active) return;
    void refresh();
    const poll = active ? window.setInterval(refresh, 500) : undefined;
    window.addEventListener("focus", refresh);
    return () => {
      if (poll !== undefined) window.clearInterval(poll);
      window.removeEventListener("focus", refresh);
    };
  }, [active, refresh, visible]);

  async function change(command: string, args?: { model: ModelId }) {
    setChanging(true);
    setError("");
    try {
      await invoke(command, args);
      if (command === "remove_model") setRemoved(n => n + 1);
      await refresh();
    } catch (failure) {
      setError(String(failure));
    } finally {
      setChanging(false);
    }
  }

  return {
    models: status?.models,
    managed: status?.managed ?? [], removed,
    remove: (model: ModelId) => change("remove_model", { model }),
    job,
    active,
    changing,
    error: error || (statusFailed ? "모델의 설치 상태를 확인하지 못했습니다." : ""),
    retry: () => { setError(""); void refresh(); },
    install: (model: ModelId) => change("install_model", { model }),
    cancel: () => change("cancel_model_install"),
  };
}

export type ModelInstall = ReturnType<typeof useModelInstall>;
