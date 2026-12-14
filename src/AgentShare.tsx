import { useState } from "react";
import { LibraryDialog } from "./LibraryTools";
import {
  libraryNumber, sharedScopeLabel, type AgentOptions, type AgentSelection, type LibraryConnection,
  type LibrarySelection, type Roster, type SharedSelection,
} from "./library";


type Props = {
  connection: LibraryConnection;
  target: LibrarySelection;
  enabled: boolean;
  shared?: SharedSelection | null;
  sharing: boolean;
  blocked: boolean;
  preparation: string;
  missingGlossary: boolean;
  finished: boolean;
  correction: number;
  roster?: Roster;
  glossary?: { name: string; text: string };
  submit: (selection: AgentSelection | null) => void;
};

export function AgentShare(props: Props) {
  const { connection, target, enabled, shared, sharing, blocked, preparation, submit } = props;
  const [open, show] = useState(false);
  const current = shared?.number === target.number && shared.revision === target.revision;
  const label = connection.toUpperCase();
  const status = current ? "공유 중 · " + sharedScopeLabel(shared)
    : shared ? libraryNumber(shared.number) + " 공유 중" : "공유 안 함";
  return <>
    <div className="library-share-row">
      <div role="status">
        <strong>{label}</strong>
        <p className="model">{enabled ? (!current && preparation) || status : "연결 꺼짐"}</p>
      </div>
      {enabled && <button className="minor" disabled={sharing || (!current && (blocked || !!preparation))}
        onClick={() => current ? submit(null) : show(true)}>
        {current ? label + " 공유 해제" : label + "로 공유"}
      </button>}
    </div>
    {enabled && open && !current && !preparation && <Approval {...props} close={() => show(false)} />}
  </>;
}

function Approval({ connection, target, shared, sharing, blocked, finished, correction, roster, glossary, missingGlossary, submit, close }:
  Props & { close: () => void }) {
  const [options, choose] = useState<AgentOptions>({});
  const speakerVersion = roster && Object.keys(roster.assignments).length ? roster.version : undefined;
  const choicesChanged = (options.correction && options.correction !== correction) ||
    (options.speaker_version && options.speaker_version !== speakerVersion) ||
    (options.glossary && options.glossary !== glossary?.text) || (!finished && Object.values(options).some(Boolean));
  return <LibraryDialog title={connection.toUpperCase() + " 공유 범위"} close={close}>
    <div className="agent-approval">
      <p>{libraryNumber(target.number)} · 버전 {target.revision}의 <strong>전체 자막</strong>을 공유합니다.
        검색·입력 필터와 관계없이 번역문, 입력 출처와 발언 종료 시각도 포함합니다.</p>
      {connection === "rest" && (
        <p>조회 키를 가진 프로그램이 자막을 읽을 수 있습니다. 연결하는 서비스의 외부 전송과 보관 설정을 확인하세요.
          발언자 이름을 꺼도 자막 속 이름은 남습니다. 공유를 해제해도 이미 보낸 내용은 회수할 수 없습니다.</p>
      )}
      <label className="agent-version">공유할 자막
        <select aria-label="공유할 자막" value={options.correction ?? 0}
          onChange={e => choose({ ...options, correction: Number(e.target.value) || undefined })}>
          <option value={0}>원본</option>
          {finished && correction > 0 && <option value={correction}>교정본 {correction}</option>}
        </select>
      </label>
      <p>{options.correction
        ? "교정한 줄에는 최신 원문과 새 번역만 포함합니다. 나머지 줄은 그대로 두고 제목은 보관함 번호로 표시합니다."
        : "저장된 제목과 교정 전 자막을 공유합니다."}</p>
      {finished ? <>
        <label><input type="checkbox" disabled={!speakerVersion} checked={!!options.speaker_version}
          onChange={e => choose({ ...options, speaker_version: e.target.checked ? speakerVersion : undefined })} />
          발언자 이름 포함{!speakerVersion && " · 발언에 지정된 이름 없음"}</label>
        <label><input type="checkbox" aria-label="중요 표시 포함" checked={!!options.bookmarks}
          onChange={e => choose({ ...options, bookmarks: e.target.checked })} />중요 표시 포함</label>
        <label><input type="checkbox" disabled={!glossary?.text} checked={!!options.glossary}
          onChange={e => choose({ ...options, glossary: e.target.checked ? glossary?.text : undefined })} />
          자막과 일치한 용어의 한·영 표기 포함 · {missingGlossary ? "연결했던 용어집을 찾을 수 없음" : glossary?.name ?? "선택한 용어집 없음"}</label>
        <p>저장된 문서는 제외합니다. 공유한 교정본, 발언자 배정 또는 중요 표시가 바뀌면 다시 승인해야 합니다.</p>
      </> : <p>자막을 종료하면 교정본과 추가 정보를 선택할 수 있습니다.</p>}
      {shared && <p>기존 {libraryNumber(shared.number)} 공유는 종료됩니다.</p>}
      {choicesChanged && <p role="alert">공유 대상이 바뀌었습니다. 창을 닫고 다시 선택하세요.</p>}
    </div>
    <footer className="agent-confirm"><button className="primary" disabled={blocked || sharing || !!choicesChanged} onClick={() => {
      submit(Object.values(options).some(Boolean) ? { ...target, options } : target);
      close();
    }}>공유 시작</button></footer>
  </LibraryDialog>;
}
