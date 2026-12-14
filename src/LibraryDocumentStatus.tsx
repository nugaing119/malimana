import { useCallback, useRef } from "react";
import { useDraftUpdates, type Status } from "./CodexConnection";
import { documentNames } from "./document-types";
import type { LibraryItem, LibrarySelection } from "./library";

type Share = Status["shared_library"];

function matches(item: LibrarySelection, shared: Share) {
  return item.number === shared?.number && item.revision === shared.revision;
}

// Only one recording can be shared. Read its ticket when the list opens.
// An empty filtered page must still notice the arrival of a matching draft.
export function useListDraft(active: boolean, items: LibraryItem[], shared: Share, refresh: () => Promise<void>, watchFiltered: boolean) {
  const current = shared && (watchFiltered || items.some(item => matches(item, shared))) ? shared : null;
  const retryButton = useRef<HTMLButtonElement>(null);
  const number = current?.number;
  const check = useCallback(async () => {
    await refresh();
    if (number && retryButton.current && document.activeElement === retryButton.current) {
      const row = document.getElementById("library-item-" + number);
      const fallback = document.querySelector<HTMLElement>("#library-query input[type=search]");
      (row?.matches(":enabled") ? row : fallback)?.focus();
    }
  }, [refresh, number]);
  const updates = useDraftUpdates(active && !!current, current?.draft_request?.ready === false, check);
  return { current, retryButton, ...updates };
}

export function LibraryDocumentStatus({item, draft}: {
  item: LibraryItem;
  draft: ReturnType<typeof useListDraft>;
}) {
  const {current,failed} = draft;
  const matching = matches(item, current);
  const request = matching ? current?.draft_request : undefined;
  const saved = item.document;
  return <span className="library-document-status" aria-live={matching ? "polite" : undefined}>
    {matching && failed ? <span className="error">초안 확인 실패</span> : request &&
      <span className={request.ready ? "draft-arrived" : "draft-waiting"}
        title={request.ready ? "검수 후 새 버전으로 저장하세요." : "Codex에서 $malimana를 실행하세요."}>
        {request.ready ? "초안 도착" : "작성 대기"}
        {request.document_type && " · " + documentNames[request.document_type]}
      </span>}
    {saved ? <span className="document-saved">{documentNames[saved.document_type]} 완료 · {saved.edition}판</span>
      : !request && !(matching && failed) && <span className="captions-only">자막만 저장</span>}
  </span>;
}
