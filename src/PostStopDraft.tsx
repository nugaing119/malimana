import { invoke } from "@tauri-apps/api/core";
import { useContext, useState } from "react";
import { requestDraft, cancelDraft, useDraftUpdates, CodexConnection, connectionLabel, DraftModeSelect, type DraftMode } from "./CodexConnection";
import { documentNames } from "./document-types";
import { LibraryDialog } from "./LibraryTools";
import { libraryNumber, sharedScopeLabel, type LibrarySelection } from "./library";

type Props = {
  target: LibrarySelection;
  blocked: boolean;
  active: boolean;
  review: (requestId: string) => void;
  manage: (record: LibrarySelection) => void;
};

export default function PostStopDraft({target, blocked, active, review, manage}: Props) {
  const {status, changing, settings, refresh, approve} = useContext(CodexConnection)!;
  const {number,revision} = target;
  const shared = status?.shared_library;
  const current = shared?.number === number && shared.revision === revision ? shared : null;
  const request = current?.draft_request;
  const [mode, choose] = useState<DraftMode>("auto");
  const [latest, setLatest] = useState<number>();
  const [correction, select] = useState<number | null>(null);
  const [pending, setPending] = useState(false);
  const [error, fail] = useState("");
  const {failed: unavailable, retry} = useDraftUpdates(active && !blocked && !pending, request?.ready === false, refresh);
  const disabled = changing || pending || blocked || unavailable;

  async function act(action: "start" | "approve" | "cancel") {
    if (disabled || !status) return;
    const documentType = mode === "auto" ? null : mode;
    setPending(true);
    fail("");
    try {
      if (action === "approve") {
        await approve({number, revision, correction, documentType});
        setLatest(undefined);
      } else if (current) {
        const target = {number,revision,view_id:current.view?.id ?? null};
        if (action === "cancel" && request && !request.ready) {
          await cancelDraft({target,requestId:request.request_id},false);
        } else if (action === "start" && !request) {
          await requestDraft(target,mode);
        }
        await refresh();
      } else if (!shared && action === "start") {
        select(null);
        setLatest(await invoke<number>("caption_edit_version",{number,revision}));
      }
    } catch (e) {
      setLatest(undefined);
      fail(String(e));
    } finally {
      setPending(false);
    }
  }

  return <section className="result-codex" aria-label="Codex 문서 작성">
    <div className="result-connection">
      <strong>Codex</strong>
      <span>{unavailable ? "연결 확인 실패" : connectionLabel(status)}</span>
      {status && !unavailable && <button className="minor" disabled={pending || changing} onClick={retry}>상태 확인</button>}
    </div>
    <div className="result-request">
      {unavailable ? <button className="minor" onClick={retry}>다시 확인</button>
        : !status ? <button className="minor" onClick={settings}>Codex 연결 설정</button>
        : shared && !current ? <>
          <span>{libraryNumber(shared.number)} 공유 중</span>
          <button className="minor" disabled={disabled} onClick={()=>manage(shared)}>공유 기록 확인</button>
        </> : request ? <>
          <span role="status">
            {request.document_type ? documentNames[request.document_type] : "자동 선택"} · {sharedScopeLabel(current!)} · {" "}
            {request.ready ? "초안 도착 · 미저장" : <>초안 대기 중 · Codex에서 <code>$malimana</code>를 실행하세요.</>}
          </span>
          {request.ready
            ? <button className="primary" disabled={disabled} onClick={()=>review(request.request_id)}>받은 초안 검수</button>
            : <button className="minor" disabled={disabled} onClick={()=>void act("cancel")}>요청 취소</button>}
        </> : <>
          {current && <span>{sharedScopeLabel(current)} 공유 중</span>}
          <DraftModeSelect mode={mode} disabled={disabled} onSelect={choose} />
          <button className="primary" disabled={disabled} onClick={()=>void act("start")}>문서 작성 요청</button>
        </>}
    </div>
    {error && <p role="alert" className="error">{error}</p>}
    {active && status && !shared && latest !== undefined &&
      <LibraryDialog title="Codex 문서 작성 요청" close={()=>{if (!pending) setLatest(undefined);}}>
        <div className="agent-approval">
          <p><strong>{libraryNumber(number)} · 버전 {revision}</strong>의 전체 자막을 MCP로 공유합니다.
            번역문, 입력 출처와 발언 종료 시각도 포함됩니다.</p>
          <label className="agent-version">공유할 자막
            <select aria-label="공유할 자막" disabled={pending} value={correction ?? 0}
              onChange={e=>select(Number(e.target.value)||null)}>
              <option value={0}>원본</option>
              {latest > 0 && <option value={latest}>교정본 {latest}</option>}
            </select>
          </label>
          <p>{correction ? "고친 줄은 교정문과 새 번역만 공유하고 기록 제목은 번호로 표시합니다."
            : "저장된 제목과 교정 전 자막을 공유합니다."}</p>
          <p>발언자 명단, 중요 표시, 용어집과 기존 문서는 제외합니다.</p>
          <p>요청을 취소해도 자막 공유는 유지됩니다. 공유를 끝내려면 ‘에이전트 공유’에서 해제하세요.</p>
          <p><strong>{mode==="auto" ? "자동 선택" : documentNames[mode]}</strong> · 승인 후 Codex에서 <code>$malimana</code>를 실행하세요. 초안은 검수 후 직접 저장합니다.</p>
        </div>
        <footer className="agent-confirm">
          <button className="primary" disabled={disabled} onClick={()=>void act("approve")}>공유하고 요청</button>
        </footer>
      </LibraryDialog>}
  </section>;
}
