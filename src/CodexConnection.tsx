import { invoke } from "@tauri-apps/api/core";
import type { DraftDelivery } from "./MeetingEditor";
import { createContext, useEffect, useState } from "react";
import { documentNames, type DocumentType } from "./document-types";
import type { LibrarySelection, SharedSelection } from "./library";

export type DraftMode = DocumentType | "auto";
export type DraftReceipt = { request_id: string; document_type: DocumentType | null; ready: boolean };
export const draftPollMs = 1500;
// Refresh once when a surface becomes visible, then poll only the pending grant.
export function useDraftUpdates(active: boolean, waiting: boolean, refresh: () => Promise<void>) {
  const [failed, setFailed] = useState(false);
  const [attempt, retry] = useState(0);
  useEffect(() => {
    if (!active) {
      setFailed(false);
      return;
    }
    let visible = true;
    let timer: number | undefined;
    async function check() {
      try {
        await refresh();
        if (!visible) return;
        setFailed(false);
        if (waiting) timer = window.setTimeout(check, draftPollMs);
      } catch {
        if (visible) setFailed(true);
      }
    }
    void check();
    return () => { visible = false; window.clearTimeout(timer); };
  }, [active, attempt, waiting, refresh]);
  return { failed, retry: () => retry(n => n+1) };
}

export function requestDraft(target: DraftDelivery["target"], mode: DraftMode) {
  return invoke<DraftReceipt & {base:number}>("request_library_draft",{
    target, documentType: mode === "auto" ? null : mode,
  });
}
export function cancelDraft(delivery: DraftDelivery, expectedReady: boolean) {
  return invoke<void>("cancel_library_draft",{...delivery,expectedReady});
}
export type Status = {
  link?: string;
  last_request_ms?: number | null;
  last_codex_request_ms?: number | null;
  share_unavailable?: boolean;
  shared_library: (SharedSelection & { title: string; draft_request?: DraftReceipt }) | null;
};
export type Approval = LibrarySelection & { correction: number | null; documentType: DocumentType | null };
export const CodexConnection = createContext<{
  status: Status | null;
  changing: boolean;
  settings: () => void;
  refresh: () => Promise<void>;
  approve: (request: Approval) => Promise<void>;
} | null>(null);

export function connectionLabel(status: Status | null) {
  if (!status) return "MCP 꺼짐";
  const stamp = (ms: number) => new Date(ms).toLocaleString("ko-KR", {
    month:"numeric", day:"numeric", hour:"2-digit", minute:"2-digit",
  });
  const state = status.link ? "MCP 준비됨 · 자동 재연결" : "MCP 준비됨 · 일회용";
  if(status.last_codex_request_ms) return state + " · Codex 최근 요청 " + stamp(status.last_codex_request_ms);
  return state + " · Codex 연결 미확인" +
    (status.last_request_ms ? " · MCP 최근 요청 " + stamp(status.last_request_ms) : "");
}

export function DraftModeSelect({ mode, disabled, onSelect }: {
  mode: DraftMode; disabled: boolean; onSelect: (mode: DraftMode) => void;
}) {
  return <select aria-label="요청 문서 유형" value={mode} disabled={disabled}
    onChange={e => onSelect(e.target.value as DraftMode)}>
    <option value="auto">자동 선택</option>
    {Object.entries(documentNames).map(([id,label]) => <option key={id} value={id}>{label}</option>)}
  </select>;
}
