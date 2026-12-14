import { invoke } from "@tauri-apps/api/core";
import type { LibrarySelection } from "./library";

type Edits = { version: number; rows: { sequence: number; text: string | null }[] };

// Imports must still match the current head. Only an existing document
// may request the corrections as they were when that version was saved.
export async function citationCorrections(
  { number, revision }: LibrarySelection,
  version: number,
  mode: "import" | "saved",
) {
  const edits = await invoke<Edits>("caption_edits", {
    number, revision, ...(mode === "saved" ? { atVersion: version } : {}),
  });
  if (edits.version !== version) throw new Error("교정본이 바뀌었습니다. 다시 확인하세요.");
  const map = new Map<number, string>();
  for (const row of edits.rows) if (row.text) map.set(row.sequence, row.text);
  return map;
}
