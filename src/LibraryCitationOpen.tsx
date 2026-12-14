import { invoke } from "@tauri-apps/api/core";
import { useEffect, useLayoutEffect, useRef, useState, type FormEvent } from "react";
import { libraryNumber, parseLibraryCitation, type LibraryCitation, type LibraryDetails } from "./library";

type Resolution =
  | { kind: "opened"; snapshot: LibraryDetails }
  | { kind: "missing_record" | "missing_caption" }
  | { kind: "version_mismatch"; current_revision: number; has_caption: boolean };
type VersionMismatch = Extract<Resolution, { kind: "version_mismatch" }> & { citation: LibraryCitation };

export function LibraryCitationOpen({ active, disabled, onOpen }: {
  active: boolean;
  disabled: boolean;
  onOpen: (snapshot: LibraryDetails, citation: LibraryCitation, opener: HTMLButtonElement) => void;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const opener = useRef<HTMLButtonElement>(null);
  const inputRef = useRef<HTMLTextAreaElement>(null);
  const confirm = useRef<HTMLButtonElement>(null);
  const requestVersion = useRef(0);
  const [input, setInput] = useState("");
  const [error, setError] = useState("");
  const [mismatch, setMismatch] = useState<VersionMismatch>();
  const [checking, setChecking] = useState(false);

  function close() {
    requestVersion.current++;
    dialog.current?.close();
    setChecking(false);
  }

  useEffect(() => {
    if (!active && dialog.current?.open) close();
  }, [active]);

  useLayoutEffect(() => {
    if (mismatch?.has_caption && !checking) confirm.current?.focus();
  }, [mismatch, checking]);

  async function resolve(citation: LibraryCitation, acceptedRevision?: number) {
    if (checking) return;
    const version = ++requestVersion.current;
    setChecking(true);
    setError("");
    try {
      const { number, revision, sequence } = citation;
      const result = await invoke<Resolution>("resolve_library_citation", { citation: { number, revision, sequence }, acceptedRevision });
      if (requestVersion.current !== version || !dialog.current?.open) return;
      switch (result.kind) {
        case "opened":
          close();
          if (opener.current) onOpen(result.snapshot, citation, opener.current);
          break;
        case "missing_record":
          setMismatch(undefined);
          setError(`보관함에서 ${libraryNumber(citation.number)} 기록을 찾을 수 없습니다.`);
          break;
        case "missing_caption":
          setMismatch(undefined);
          setError(`이 기록에 발언 순번 ${citation.sequence}이 없습니다.`);
          break;
        case "version_mismatch":
          setMismatch({ ...result, citation });
          break;
      }
    } catch (failure) {
      if (requestVersion.current === version) setError(String(failure));
    } finally {
      if (requestVersion.current === version) setChecking(false);
    }
  }

  function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (checking) return;
    try {
      const citation = parseLibraryCitation(input);
      setMismatch(undefined);
      void resolve(citation);
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : String(failure));
    }
  }

  return <>
    <button type="button" className="minor library-citation-open" ref={opener} id="library-citation-open"
      aria-haspopup="dialog" disabled={disabled} onClick={() => {
        setInput("");
        setMismatch(undefined);
        setError("");
        dialog.current?.showModal();
        inputRef.current?.focus();
      }}>출처로 열기</button>
    <dialog className="live-glossary-dialog library-citation-dialog" ref={dialog} aria-labelledby="library-citation-title"
      onCancel={event => { event.preventDefault(); close(); }}>
      <form onSubmit={submit}>
        <h2 id="library-citation-title">출처로 열기</h2>
        <label>자막 출처
          <textarea ref={inputRef} rows={3} readOnly={checking} value={input}
            placeholder="#0042, 버전 3, 발언 순번 87"
            onChange={event => {
              setInput(event.target.value);
              setMismatch(undefined);
              setError("");
            }}
            onKeyDown={event => {
              if (event.key !== "Enter" || event.shiftKey || event.nativeEvent.isComposing || event.nativeEvent.keyCode === 229) return;
              event.preventDefault();
              event.currentTarget.form?.requestSubmit();
            }} />
        </label>
        <p className="model">교정본과 종료 시각을 함께 붙여 넣어도 됩니다. 해당 순번의 저장된 원문이 열립니다.</p>
        {mismatch && <div className="library-citation-version" role="status">
          <p>인용 버전 {mismatch.citation.revision} / 현재 버전 {mismatch.current_revision}</p>
          <p>{mismatch.has_caption ? "현재 버전에 같은 발언 순번이 있습니다." : "현재 버전에서 인용한 발언 순번을 찾을 수 없습니다."}</p>
        </div>}
        {error && <p className="error" role="alert">{error}</p>}
        {checking && <p className="model" role="status">자막 출처를 확인하는 중…</p>}
        <div className="live-glossary-actions">
          <button type="button" className="minor" onClick={close}>닫기</button>
          {mismatch?.has_caption ? <button type="button" className="primary" ref={confirm}
            aria-disabled={checking || undefined}
            onClick={() => void resolve(mismatch.citation, mismatch.current_revision)}>현재 버전에서 확인</button>
            : <button type="submit" className="primary" aria-disabled={checking || undefined}
              disabled={!input.trim()}>자막 열기</button>}
        </div>
      </form>
    </dialog>
  </>;
}
