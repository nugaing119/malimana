import { invoke } from "@tauri-apps/api/core";
import { useState, type ReactNode } from "react";

export type LocalModelStatus = "checking" | "unavailable" | "missing" | "runtime_missing" | "ready";

export function SetupNotice({ id, message, children }: { id?: string; message: string; children?: ReactNode }) {
  return (
    <div className="setup-notice">
      <p id={id} role="status">{message}</p>
      {children}
    </div>
  );
}

export function PrivacySettingsButton({ pane, label }: {
  pane: "microphone" | "system" | "accessibility";
  label: string;
}) {
  const [opening, setOpening] = useState(false);
  const [error, setError] = useState("");

  async function open() {
    setOpening(true);
    setError("");
    try {
      await invoke("open_privacy_settings", { pane });
    } catch (failure) {
      setError(String(failure));
    } finally {
      setOpening(false);
    }
  }

  return <>
    <button className="minor" disabled={opening} onClick={() => void open()}>{label}</button>
    {error && <p className="error setup-notice-error" role="alert">{error}</p>}
  </>;
}
