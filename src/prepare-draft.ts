import type { LibraryDetails } from "./library";
import type { Draft } from "./MeetingEditor";
import { citationCorrections } from "./citation-corrections";
import { parseCodexDraft } from "./codex-draft";

// Clipboard and MCP deliveries are subject to the same evidence checks.
export async function prepareDraft(raw: string, details: LibraryDetails, correction: number, base: number): Promise<Draft> {
  const {session} = details;
  const draft = parseCodexDraft(raw, details, correction, new Set(session.captions.map(c => c.sequence)));
  const corrections = draft.correction ? await citationCorrections(details, draft.correction, "import") : undefined;
  return {
    base, imported:{correction:draft.correction}, corrections,
    body:{
      document_type:draft.document_type, title:draft.title, entries:draft.entries,
      date:new Date(session.created_at).toLocaleDateString("sv-SE"), attendees:"",
    },
  };
}
