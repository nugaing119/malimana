import { invoke } from "@tauri-apps/api/core";
import { useEffect, useMemo, useRef, useState } from "react";
import type { GlossarySettings } from "./LiveGlossary";

type Link = { key: string; id: string | null };
export function useMeetingGlossary(
  number: number | undefined,
  revision: number | undefined,
  active: boolean,
  settings: GlossarySettings,
) {
  const key = number + "/" + revision;
  const [link, setLink] = useState<Link>();
  const [error, fail] = useState("");
  const [saving, wait] = useState(false);
  const [attempt, retry] = useState(0);
  const request = useRef(0);
  useEffect(() => {
    const token = ++request.current;
    setLink(undefined);
    fail("");
    wait(false);
    if (!active || number === undefined || revision === undefined) return;
    invoke<string | null>("meeting_glossary", { number, revision })
      .then((id) => {
        if (request.current === token) setLink({ key, id });
      })
      .catch((e) => {
        if (request.current === token) fail(String(e));
      });
    return () => {
      request.current++;
    };
  }, [active, key, number, revision, attempt]);
  const ready = active && link?.key === key;
  const id = ready ? link.id : null;
  const missing = !!id && !settings.glossaries.some((g) => g.id === id);
  const value = useMemo(
    () => (id === null ? settings : { ...settings, selected: missing ? "" : id }),
    [id, missing, settings],
  );
  async function select(glossary: string | null) {
    if (!ready || saving) return;
    const token = ++request.current;
    wait(true);
    fail("");
    try {
      await invoke("set_meeting_glossary", { number, revision, glossary });
      if (request.current === token) setLink({ key, id: glossary });
    } catch (e) {
      if (request.current === token) fail(String(e));
    } finally {
      if (request.current === token) wait(false);
    }
  }
  return { value, missing, ready, saving, pinned: id !== null, select, error, reload: () => retry((n) => n + 1) };
}
