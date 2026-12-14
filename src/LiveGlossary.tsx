import { invoke } from "@tauri-apps/api/core";
import { useEffect, useRef, useState, type FormEvent } from "react";
import { evidenceForText, type GlossaryEvidence } from "./glossary-candidates";
import { libraryNumber } from "./library";

type Glossary = { id: string; name: string; text: string; whisperHints?: boolean; evidence?: GlossaryEvidence[] };
export type GlossarySettings = { selected: string; glossaries: Glossary[] };
const storageKey = "malimana.live-glossaries";
const topics = { development: "AI와 개발", identity: "클라우드·인증", database: "데이터베이스" };
type Topic = keyof typeof topics;
const emptyDraft: Glossary = { id: "", name: "", text: "" };

export function persistGlossaries(settings: GlossarySettings) {
  localStorage.setItem(storageKey, JSON.stringify(settings));
}

export function loadGlossaries(): GlossarySettings {
  try {
    const saved = JSON.parse(localStorage.getItem(storageKey) ?? "null");
    if (saved && Array.isArray(saved.glossaries)) {
      const glossaries = saved.glossaries.filter((item: unknown): item is Glossary =>
        !!item && typeof item === "object" && "id" in item && typeof item.id === "string"
        && "name" in item && typeof item.name === "string" && "text" in item && typeof item.text === "string"
        && (!("whisperHints" in item) || typeof item.whisperHints === "boolean")
      );
      return { selected: glossaries.some((item: Glossary) => item.id === saved.selected) ? saved.selected : "", glossaries };
    }
  } catch { /* The app can start with an empty glossary when local storage is unavailable. */ }
  return { selected: "", glossaries: [] };
}

export function LiveGlossaryControls({ value, onChange, onUseOnce }: {
  onUseOnce: (id: string | null) => void;
  value: GlossarySettings;
  onChange: (next: GlossarySettings) => void;
}) {
  const [topic, setTopic] = useState<Topic>("development");
  const [once, setOnce] = useState(false);
  const [draft, setDraft] = useState<Glossary | null>(null);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState("");
  const dialog = useRef<HTMLDialogElement>(null);
  const editing = draft !== null;
  const selected = value.glossaries.find((item) => item.id === value.selected);
  const evidence = draft ? evidenceForText(draft.text, draft.evidence) : [];
  useEffect(() => { if (editing) dialog.current?.showModal(); }, [editing]);

  function update(next: GlossarySettings) {
    try {
      persistGlossaries(next);
      onChange(next);
      setError("");
      return true;
    } catch {
      setError("용어집을 이 Mac에 저장하지 못했습니다.");
      return false;
    }
  }

  function nameExists(name:string, exceptId?:string) {
    return value.glossaries.some(item=>item.id!==exceptId && item.name.toLowerCase()===name.toLowerCase());
  }

  async function save(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!draft || saving) return;
    const name = draft.name.trim();
    const text = draft.text.trim();
    if (!name || !text) {
      setError("용어집 이름과 용어를 입력해 주세요.");
      return;
    }
    if (nameExists(name,draft.id)) {
      setError("같은 이름의 용어집이 있습니다.");
      return;
    }
    setSaving(true);
    setError("");
    try {
      await invoke("validate_live_glossary", { text });
      const evidence = evidenceForText(text, draft.evidence);
      const item = { ...draft, id: draft.id || crypto.randomUUID(), name, text, evidence };
      const glossaries = draft.id
        ? value.glossaries.map((old) => old.id === draft.id ? item : old)
        : [...value.glossaries, item];
      if (update({ selected: once ? value.selected : item.id, glossaries })) {
        if (once) onUseOnce(item.id);
        dialog.current?.close();
      }
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : String(failure));
    } finally {
      setSaving(false);
    }
  }

  async function startTechnical() {
    setSaving(true);
    try {
      const text = await invoke<string>("technical_glossary", { topic });
      const title = topics[topic];
      let name: string = title;
      let counter = 2;
      while (nameExists(name)) name = title + " " + counter++;
      setOnce(topic !== "development");
      setDraft({ id: "", name, text: text.trim(), whisperHints: false });
      setError("");
    } catch (e) {
      setError(String(e));
    } finally {
      setSaving(false);
    }
  }

  function remove() {
    if (!draft?.id || saving) return;
    if (update({ selected: "", glossaries: value.glossaries.filter((item) => item.id !== draft.id) })) {
      dialog.current?.close();
    }
  }

  return <div className="live-glossary-control">
    <label htmlFor="live-glossary">기본 용어집</label>
    <select id="live-glossary" value={value.selected}
      onChange={(event) => { update({ ...value, selected: event.target.value }); }}>
      <option value="">사용 안 함</option>
      {value.glossaries.map((item) => <option key={item.id} value={item.id}>{item.name}</option>)}
    </select>
    <button type="button" className="minor" onClick={() => {
      setError("");
      setOnce(false);
      setDraft(selected ?? emptyDraft);
    }} disabled={saving}>용어집 관리</button>
    <label htmlFor="glossary-topic">분야</label>
    <select id="glossary-topic" value={topic} disabled={saving} onChange={e=>setTopic(e.target.value as Topic)}>
      {Object.entries(topics).map(([key,title])=><option key={key} value={key}>{title}</option>)}
    </select>
    <button type="button" className="minor" disabled={saving} onClick={() => void startTechnical()}>
      기술 용어집 추가
    </button>
    {!draft && error && <p className="error" role="alert">{error}</p>}
    {draft && <dialog className="live-glossary-dialog" aria-labelledby="live-glossary-heading"
      ref={dialog} onClose={() => { setDraft(null); setError(""); }}
      onCancel={(event) => { if (saving) event.preventDefault(); }}>
      <form onSubmit={save}>
        <div className="heading">
          <h2 id="live-glossary-heading">실시간 자막 용어집</h2>
          {draft.id && <button type="button" className="minor" disabled={saving}
            onClick={() => { setDraft(emptyDraft); setError(""); }}>새 용어집</button>}
        </div>
        {!draft.id && <label className="preset-scope">저장 후 적용
          <select value={once ? "once" : "default"} onChange={e => setOnce(e.target.value === "once")} disabled={saving}>
            <option value="once">이번 회의만 · 기존 기본값 유지</option>
            <option value="default">다음 회의에도 기본으로 사용</option>
          </select>
        </label>}
        {draft.whisperHints === false && <p className="model">음성을 인식한 뒤 등록된 표기만 교정합니다. 저장 후 이 용어집에서 인식 힌트를 켤 수 있습니다.</p>}
        <label>이름
          <input value={draft.name} maxLength={50} required disabled={saving}
            onChange={(event) => setDraft({ ...draft, name: event.target.value })} />
        </label>
        <label>용어
          <textarea value={draft.text} rows={7} maxLength={4000} required disabled={saving}
            aria-describedby="live-glossary-format" placeholder="비슈케크 | Bishkek | 비쉬케크"
            onChange={(event) => setDraft({ ...draft, text: event.target.value })} />
        </label>
        <small id="live-glossary-format">최대 40개 · 한 줄에 한국어 | 영어 | 별칭을 입력하세요. 별칭은 쉼표로 나눕니다. 다른 뜻도 있는 약어는 별칭에서 빼세요.</small>
        {evidence.length > 0 && <details className="glossary-evidence">
          <summary>보관함 근거</summary>
          <ul>{evidence.map((item) =>
            <li key={JSON.stringify([item.korean, item.english, item.alias])}>
              {item.korean} · {item.english}{item.alias ? ` · 별칭 ${item.alias}` : ""} · {item.restored && "백업 당시 번호 (현재 근거 미확인) "}{libraryNumber(item.number)} 버전 {item.revision} · 발언 {item.sequence}
            </li>
          )}</ul>
        </details>}
        {error && <p className="error" role="alert">{error}</p>}
        <div className="live-glossary-actions">
          {draft.id && <button type="button" className="danger" disabled={saving} onClick={remove}>삭제</button>}
          <button type="button" className="minor" disabled={saving} onClick={() => dialog.current?.close()}>닫기</button>
          <button type="submit" className="primary" disabled={saving}>저장</button>
        </div>
      </form>
    </dialog>}
  </div>;
}
