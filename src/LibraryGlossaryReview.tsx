import { invoke } from "@tauri-apps/api/core";
import { useEffect, useRef, useState, type FormEvent } from "react";
import { addGlossaryCandidates, glossaryCaptionData, glossaryRequest, parseGlossaryCandidates, type GlossaryCandidate } from "./glossary-candidates";
import { captionTimestamp, inputLabel, type SavedSession } from "./LiveCaptionHistory";
import { persistGlossaries, type GlossarySettings } from "./LiveGlossary";
import { type LibraryItem } from "./library";

export function LibraryGlossaryReview({ item, session, settings, onChange, disabled }: {
  item: LibraryItem;
  session: SavedSession;
  settings: GlossarySettings;
  onChange: (settings: GlossarySettings) => void;
  disabled: boolean;
}) {
  const [open, setOpen] = useState(false);
  const [raw, setRaw] = useState("");
  const [candidates, setCandidates] = useState<GlossaryCandidate[]>([]);
  const [checked, setChecked] = useState<Set<number>>(() => new Set());
  const [destination, setDestination] = useState("");
  const [name, setName] = useState("");
  const [copyStatus, setCopyStatus] = useState("");
  const [copyFallback, setCopyFallback] = useState<{ label: string; text: string } | null>(null);
  const [checking, setChecking] = useState(false);
  const [saving, setSaving] = useState(false);
  const [status, setStatus] = useState("");
  const [error, setError] = useState("");
  const dialog = useRef<HTMLDialogElement>(null);
  const mounted = useRef(true);
  const latest = useRef(settings);
  latest.current = settings;
  const source = { number: item.number, revision: item.revision, captions: session.captions };
  const prompt = glossaryRequest(item.number, item.revision);
  const [originalLanguage, translationLanguage] = session.direction.split("-");
  const working = checking || saving;

  useEffect(() => {
    if (open) dialog.current?.showModal();
  }, [open]);
  useEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; };
  }, []);

  async function copy(text: string, label: string) {
    try {
      await navigator.clipboard.writeText(text);
      setCopyStatus(`${label}을 복사했습니다.`);
      setCopyFallback(null);
    } catch {
      setCopyFallback({ label, text });
      setCopyStatus("아래 내용을 선택해서 복사해 주세요.");
    }
  }

  function verify(values: readonly GlossaryCandidate[], glossaryText?: string) {
    return invoke("validate_library_glossary_evidence", {
      number: source.number,
      revision: source.revision,
      candidates: values.map(({ korean, english, aliases, caption }) => ({ korean, english, aliases, sequence: caption.sequence })),
      glossaryText,
    });
  }

  async function review() {
    if (working) return;
    setChecking(true);
    setStatus("");
    setError("");
    setCandidates([]);
    setChecked(new Set());
    try {
      const parsed = parseGlossaryCandidates(raw, source);
      await verify(parsed);
      if (mounted.current) setCandidates(parsed);
    } catch (failure) {
      if (mounted.current) setError(failure instanceof Error ? failure.message : String(failure));
    } finally {
      if (mounted.current) setChecking(false);
    }
  }

  async function save(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (working || disabled || !checked.size) return;
    const selected = candidates.filter((_, index) => checked.has(index));
    const snapshot = settings;
    const existing = snapshot.glossaries.find(glossary => glossary.id === destination);
    const bookName = existing?.name ?? name.trim();
    if (!bookName) return;
    if (destination && !existing) {
      setError("저장할 용어집을 다시 선택해 주세요.");
      return;
    }
    if (!existing && snapshot.glossaries.some(glossary => glossary.name.toLowerCase() === bookName.toLowerCase())) {
      setError("같은 이름의 용어집이 있습니다. 기존 용어집을 선택해 주세요.");
      return;
    }
    setSaving(true);
    setError("");
    try {
      const updated = addGlossaryCandidates(existing?.text ?? "", existing?.evidence, selected, source);
      await verify(selected, updated.text);
      if (!mounted.current) return;
      if (latest.current !== snapshot) {
        setError("용어집이 바뀌었습니다. 후보를 다시 저장해 주세요.");
        return;
      }
      const glossary = { ...existing, id: existing?.id ?? crypto.randomUUID(), name: bookName, ...updated };
      const next = {
        selected: snapshot.selected,
        glossaries: existing
          ? snapshot.glossaries.map(old => old.id === glossary.id ? glossary : old)
          : [...snapshot.glossaries, glossary],
      };
      persistGlossaries(next);
      onChange(next);
      setRaw("");
      setCandidates([]);
      setChecked(new Set());
      setName("");
      setStatus(`${selected.length}개 후보를 ‘${bookName}’에 반영했습니다.`);
      dialog.current?.close();
    } catch (failure) {
      if (mounted.current) setError(failure instanceof Error ? failure.message : String(failure));
    } finally {
      if (mounted.current) setSaving(false);
    }
  }

  return <>
    <button className="minor" disabled={disabled || !session.captions.length} onClick={() => {
      if (!raw) setDestination("");
      setStatus("");
      setError("");
      setCopyStatus("");
      setCopyFallback(null);
      setOpen(true);
    }}>용어 후보</button>
    {!open && status && <span role="status" className="model">{status}</span>}
    {open && <dialog ref={dialog} className="live-glossary-dialog library-glossary-dialog" aria-labelledby="library-glossary-heading"
      onCancel={event => { if (working) event.preventDefault(); }}
      onClose={() => setOpen(false)}>
      <form onSubmit={save}>
        <h2 id="library-glossary-heading">용어 후보 검토</h2>
        <p className="model">에이전트에게 요청문을 보내세요. MCP 연결을 사용하지 않는 경우 자막 자료도 함께 보냅니다.</p>
        <div className="library-glossary-actions">
          <button type="button" className="minor" onClick={() => void copy(prompt, "요청문")} disabled={working}>에이전트 요청 복사</button>
          <button type="button" className="minor" onClick={() => void copy(glossaryCaptionData(source), "자막 자료")} disabled={working}>자막 자료 복사</button>
          {copyStatus && <small role="status">{copyStatus}</small>}
        </div>
        {copyFallback && <textarea readOnly value={copyFallback.text} rows={4} aria-label={copyFallback.label} />}
        <label>에이전트가 반환한 후보
          <textarea value={raw} rows={4} maxLength={16000} disabled={working}
            onChange={event => { setRaw(event.target.value); setCandidates([]); setChecked(new Set()); setError(""); }} />
        </label>
        <div className="library-glossary-actions">
          <button type="button" className="minor" disabled={working || !raw.trim()} onClick={() => void review()}>
            {checking ? "근거 확인 중…" : "후보 확인"}
          </button>
        </div>
        {candidates.length > 0 && <>
          <ul className="library-glossary-candidates" aria-label="검토할 후보">
            {candidates.map((candidate, index) => (
              <li key={index}>
                <label className="candidate-choice">
                  <input type="checkbox" checked={checked.has(index)} disabled={saving} onChange={event => {
                    const selected = event.target.checked;
                    setChecked(previous => {
                      const next = new Set(previous);
                      if (selected) next.add(index);
                      else next.delete(index);
                      return next;
                    });
                  }} />
                  <strong>{candidate.korean} · {candidate.english}</strong>
                </label>
                {candidate.aliases.length > 0 && <small>별칭 · {candidate.aliases.join(", ")}</small>}
                <small>발언 {candidate.caption.sequence}
                  {candidate.caption.end_ms !== undefined && ` · ${captionTimestamp(candidate.caption.end_ms)}`}
                  {candidate.caption.input && ` · ${inputLabel[candidate.caption.input]}`}
                </small>
                <p><small>원문 </small><span lang={originalLanguage}>{candidate.caption.original}</span></p>
                {candidate.caption.translation && <p className="model"><small>번역 </small>
                  <span lang={translationLanguage}>{candidate.caption.translation}</span>
                </p>}
              </li>
            ))}
          </ul>
          <p className="model">선택한 용어집에만 반영합니다. 다음 자막 시작 전에 ‘이번 회의 용어집’에서 사용할 사전을 고르세요.</p>
          <label>저장할 용어집
            <select value={destination} disabled={saving} onChange={event => setDestination(event.target.value)}>
              <option value="">새 용어집</option>
              {settings.glossaries.map(glossary => <option key={glossary.id} value={glossary.id}>{glossary.name}</option>)}
            </select>
          </label>
          {!destination && <label>새 용어집 이름
            <input value={name} maxLength={50} disabled={saving} onChange={event => setName(event.target.value)} required />
          </label>}
        </>}
        {error && <p className="error" role="alert">{error}</p>}
        <div className="live-glossary-actions">
          <button type="button" className="minor" disabled={working} onClick={() => dialog.current?.close()}>닫기</button>
          <button className="primary" disabled={working || disabled || !checked.size || (!destination && !name.trim())}>
            {saving ? "저장 중…" : "선택한 후보 반영"}
          </button>
        </div>
      </form>
    </dialog>}
  </>;
}
