import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import { libraryNumber, type LibraryItem } from "./library";

export function HomePanel({ onSetup, onLive, onTranslate, onLibrary, onRecord, onConnections, textModel, onModels }: {
  onSetup: () => void;
  onLive: () => void;
  onTranslate: () => void;
  onLibrary: () => void;
  onRecord: (number: number) => void;
  onConnections: () => void;
  textModel: string;
  onModels: () => void;
}) {
  const [recent, setRecent] = useState<LibraryItem[] | null>(null);
  const [error, setError] = useState("");
  useEffect(() => {
    let current = true;
    invoke<LibraryItem[]>("list_library", { query: "", cursor: null })
      .then(items => { if (current) setRecent(items.slice(0, 5)); })
      .catch(failure => { if (current) setError(String(failure)); });
    return () => { current = false; };
  }, []);
  return <section className="home-workspace" aria-label="홈">
    <div className="heading"><h1>홈</h1><button id="open-caption-setup" className="minor" onClick={onSetup}>자막 설정 안내</button></div>
    <div className="home-launchers">
      <button className="home-launch" onClick={onLive}>
        <img src="/brand/mascot/listening.png" width="80" height="80" alt="" />
        <span><strong>실시간 자막</strong><small>마이크·시스템 소리</small></span>
      </button>
      <button className="home-launch" onClick={onTranslate}>
        <img src="/brand/mascot/translating.png" width="80" height="80" alt="" />
        <span><strong>텍스트 번역</strong><small>한국어 ↔ 영어</small></span>
      </button>
    </div>
    <section className="home-recent" aria-labelledby="home-recent-title">
      <div className="heading"><h2 id="home-recent-title">최근 저장한 자막</h2>
        <button className="minor" onClick={onLibrary}>보관함 열기</button>
      </div>
      {error ? <p className="error" role="alert">{error}</p>
        : !recent ? <p role="status">불러오는 중…</p>
        : !recent.length ? <p className="model">실시간 자막을 보관함에 저장하면 여기에 표시됩니다.</p>
        : <ul>{recent.map(item => <li key={item.number}><button onClick={() => onRecord(item.number)}>
          <span className="library-number">{libraryNumber(item.number)}</span>
          <strong>{item.title}</strong>
          <time dateTime={new Date(item.created_at).toISOString()}>{new Date(item.created_at).toLocaleDateString("ko-KR")}</time>
        </button></li>)}</ul>}
    </section>
    <div className="home-tools">
      <button onClick={onModels}><span>텍스트 번역 모델 <strong>{textModel}</strong></span></button>
      <button onClick={onConnections}><span>에이전트 연결 <strong>공유 설정 열기</strong></span></button>
    </div>
  </section>;
}
