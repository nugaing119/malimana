import { Channel, invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { LiveDirection, Row } from "./LiveCaptionHistory";

export type CaptionPhase = "idle" | "preparing" | "capturing" | "pausing" | "paused" | "resuming" | "stopping";
type Control = "pause" | "resume" | "stop" | "bookmark";
type NativeAction = Control | "closed" | "passthrough" | "interactive" | "shielded";
type Shortcut = "toggle" | "pause" | "mouse" | "bookmark" | "unavailable";
const shieldKey = "malimana.overlay.share-hidden";
export const hasCaptionPanel = /Macintosh/.test(navigator.userAgent);

function caption(row: Row) {
  return {
    sequence: row.sequence,
    finalized: row.finalized,
    source: row.input === "microphone" ? "마이크" : row.input === "system" ? "시스템 소리" : null,
    original: row.original,
    translation: row.translation ?? null,
    translationError: row.translation_error ?? null,
  };
}

function savedShield() {
  try { return localStorage.getItem(shieldKey) === "1"; }
  catch { return false; }
}

export function useCaptionOverlay(
  visible: boolean,
  phase: CaptionPhase,
  status: string,
  direction: LiveDirection,
  sessionGeneration: number,
  rows: readonly Row[],
  onAction: (action: Control) => void,
) {
  const controls = useRef<Channel<NativeAction> | null>(null);
  const actionHandler = useRef(onAction);
  const [open, setOpen] = useState(false);
  const [error, setError] = useState("");
  const [passThrough, setPassThrough] = useState(false);
  const [shielded, setShielded] = useState(savedShield);
  const [hiding, setHiding] = useState(false);
  const blocked = useRef(shielded);
  const [conflict, setConflict] = useState(false);
  const commands = useRef(Promise.resolve());
  const enqueue = useCallback((command: () => Promise<void>) => {
    const job = commands.current.then(command);
    commands.current = job.catch(() => {});
    return job;
  }, []);
  const frame = useMemo(() => {
    const latest = rows.at(-1);
    const mode = latest?.direction ?? direction;
    const bilingual = mode === "ko-en" || mode === "en-ko";
    const row = bilingual && !latest?.translation && !latest?.translation_error
      ? rows.slice(-24).reverse().find(candidate => candidate.direction === mode && candidate.translation) ?? latest
      : latest;
    // Anchor history at the displayed line, not at a pending translation or draft.
    const previous = row ? rows.filter(item => item.finalized && item.direction === mode &&
      item.sequence < row.sequence).slice(-4).map(caption) : [];
    return {
      phase,
      status: status || (latest ? "자막 중지됨" : "자막 시작 대기"),
      bilingual,
      sessionGeneration,
      caption: row ? caption(row) : null,
      previous,
    };
  }, [phase, status, direction, sessionGeneration, rows]);
  const currentFrame = useRef(frame);
  useLayoutEffect(() => { actionHandler.current = onAction; }, [onAction]);

  useEffect(() => {
    currentFrame.current = frame;
    const channel = controls.current;
    if (!channel) return;
    void enqueue(async () => {
      if (controls.current !== channel || currentFrame.current !== frame || blocked.current) return;
      await invoke("update_caption_overlay", { id: channel.id, frame });
    }).catch(failure => {
      if (controls.current === channel) setError(String(failure));
    });
  }, [frame, enqueue]);

  useEffect(() => () => {
    const channel = controls.current;
    controls.current = null;
    if (channel) void enqueue(() => invoke("close_caption_overlay", { id: channel.id })).catch(() => {});
  }, [enqueue]);

  function closed() {
    controls.current = null;
    setOpen(false);
    setPassThrough(false);
  }

  function rememberShield(value: boolean) {
    blocked.current = value;
    setShielded(value);
    try { localStorage.setItem(shieldKey, value ? "1" : "0"); }
    catch { setError("공유 전 숨김 설정은 이번 실행에만 적용됩니다."); }
  }

  async function closePanel() {
    const channel = controls.current;
    if (!channel) return;
    await enqueue(() => invoke("close_caption_overlay", { id: channel.id }));
    if (controls.current === channel) closed();
  }

  async function toggleShield() {
    setError("");
    if (shielded) {
      rememberShield(false);
      return;
    }
    blocked.current = true;
    setHiding(true);
    try {
      await closePanel();
      rememberShield(true);
    } catch {
      blocked.current = false;
      setError("작은 창을 숨기지 못했습니다. 공유 전에 창을 직접 닫아 주세요.");
    } finally { setHiding(false); }
  }

  async function toggle(keyboardFocus: boolean) {
    if (blocked.current) return;
    setError("");
    if (controls.current) {
      try { await closePanel(); }
      catch (failure) { setError(String(failure)); }
      return;
    }
    const channel = new Channel<NativeAction>();
    channel.onmessage = action => {
      if (controls.current !== channel) return;
      if (action === "closed" || action === "shielded") {
        closed();
        if (action === "shielded") rememberShield(true);
      } else if (action === "passthrough" || action === "interactive") {
        setPassThrough(action === "passthrough");
      } else {
        actionHandler.current(action);
      }
    };
    controls.current = channel;
    setOpen(true);
    try {
      await enqueue(async () => {
        if (controls.current !== channel || blocked.current) return;
        await invoke("open_caption_overlay", { controls: channel, frame: currentFrame.current, keyboardFocus });
      });
    } catch (failure) {
      if (controls.current !== channel) return;
      closed();
      setError(String(failure));
    }
  }

  function toggleMouse() {
    const channel = controls.current;
    if (!channel || blocked.current) return;
    void enqueue(() => invoke("toggle_caption_mouse", { id: channel.id }))
      .catch(failure => setError(String(failure)));
  }

  const handler = useRef<(shortcut: Shortcut) => void>(() => {});
  useLayoutEffect(() => {
    handler.current = shortcut => {
      if (shortcut === "bookmark" && (visible||phase!=="idle")) actionHandler.current("bookmark");
      if (shortcut === "toggle") void toggle(false);
      if (shortcut === "mouse") toggleMouse();
      if (shortcut === "pause" && (phase === "capturing" || phase === "paused")) {
        actionHandler.current(phase === "capturing" ? "pause" : "resume");
      }
      if (shortcut === "unavailable") setConflict(true);
    };
  });

  // Don't reserve system shortcuts for an idle, backgrounded main window.
  const [focused, setFocused] = useState(() => document.hasFocus());
  useEffect(() => {
    function refresh() { setFocused(document.hasFocus() && !document.hidden); }
    window.addEventListener("focus", refresh);
    window.addEventListener("blur", refresh);
    document.addEventListener("visibilitychange", refresh);
    return () => {
      window.removeEventListener("focus", refresh);
      window.removeEventListener("blur", refresh);
      document.removeEventListener("visibilitychange", refresh);
    };
  }, []);
  const enabled = hasCaptionPanel && ((visible && focused) || open || phase !== "idle");
  useEffect(() => {
    if (!enabled) return;
    let active = true;
    setConflict(false);
    const actions = new Channel<Shortcut>();
    actions.onmessage = key => { if (active) handler.current(key); };
    void enqueue(() => invoke("bind_caption_shortcuts", { actions }))
      .catch(() => { if (active) setConflict(true); });
    return () => {
      active = false;
      void enqueue(() => invoke("unbind_caption_shortcuts", { id: actions.id })).catch(() => {});
    };
  }, [enabled, enqueue]);

  return { open, error, toggle, passThrough, toggleMouse, shielded, hiding, toggleShield, conflict };
}
