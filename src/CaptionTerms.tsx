import { invoke } from "@tauri-apps/api/core";
import { createContext, useContext, useEffect, useRef, useState, type FormEvent, type ReactNode } from "react";
import { addGlossaryCandidates } from "./glossary-candidates";
import { persistGlossaries, type GlossarySettings } from "./LiveGlossary";
import type { Row } from "./LiveCaptionHistory";
import type { LibrarySelection } from "./library";
import "./caption-quality.css";

type Selection = { row: Row; phrase: string; replacement?: string };
export const EditLineContext = createContext<((sequence: number) => void) | null>(null);
export function EditLine({ sequence }: { sequence: number }) {
  const edit = useContext(EditLineContext);
  return edit ? (
    <button
      type="button"
      className="edit-saved-line"
      aria-label={"발언 " + sequence + " 교정"}
      onClick={() => edit(sequence)}
    >
      교정
    </button>
  ) : null;
}
const TermContext = createContext<((selected: Selection) => void) | null>(null);

export function AddTerm({ row }: { row: Row }) {
  const open = useContext(TermContext);
  if (!open || !row.finalized) return null;
  return (
    <button
      className="add-caption-term"
      type="button"
      aria-label={`발언 ${row.sequence} 용어 등록`}
      onMouseDown={(event) => {
        if (!window.getSelection()?.isCollapsed) event.preventDefault();
      }}
      onClick={(event) => {
        const selection = window.getSelection();
        const scope = event.currentTarget.closest(".caption-pane")?.querySelector("[data-original]");
        const phrase =
          scope &&
          selection?.anchorNode &&
          scope.contains(selection.anchorNode) &&
          scope.contains(selection.focusNode)
            ? selection.toString().trim()
            : "";
        open({ row, phrase });
      }}
    >
      용어 등록
    </button>
  );
}

// The dialog belongs to the reader so virtual scrolling cannot discard a draft.
export function CaptionTerms({
  children,
  value,
  onChange,
  source,
  disabled = false,
}: {
  children: ReactNode;
  value: GlossarySettings;
  onChange: (next: GlossarySettings) => void;
  source?: LibrarySelection;
  disabled?: boolean;
}) {
  const [selection, select] = useState<Selection | null>(null);
  useEffect(() => {
    select(null);
  }, [source?.revision]);
  return (
    <TermContext.Provider value={disabled ? null : select}>
      {children}
      {selection && (
        <TermDialog
          selection={selection}
          value={value}
          onChange={onChange}
          source={source}
          disabled={disabled}
          close={() => select(null)}
        />
      )}
    </TermContext.Provider>
  );
}

export function TermDialog({
  selection,
  value,
  onChange,
  source,
  disabled,
  close,
}: {
  selection: Selection;
  value: GlossarySettings;
  onChange: (next: GlossarySettings) => void;
  source?: LibrarySelection;
  disabled: boolean;
  close: () => void;
}) {
  const { row, phrase } = selection;
  const dialog = useRef<HTMLDialogElement>(null);
  const [alias, setAlias] = useState(phrase);
  const [ko, setKo] = useState(row.direction.startsWith("ko") ? (selection.replacement ?? "") : "");
  const [en, setEn] = useState(row.direction.startsWith("en") ? (selection.replacement ?? "") : "");
  const [destination, setDestination] = useState(value.selected);
  const [name, setName] = useState(value.glossaries.length ? "" : "개인 사전");
  const [working, setWorking] = useState(false);
  const [error, setError] = useState("");
  const [preview, setPreview] = useState("");
  const latest = useRef(value);
  latest.current = value;
  useEffect(() => {
    dialog.current?.showModal();
  }, []);
  async function submit(event: FormEvent) {
    event.preventDefault();
    if (working || disabled) return;
    const korean = ko.trim(),
      english = en.trim(),
      heard = alias.trim();
    const item = value.glossaries.find((g) => g.id === destination);
    const title = item?.name ?? name.trim();
    if (destination && !item) {
      setError("저장할 용어집을 다시 선택하세요.");
      return;
    }
    if (!title || (!item && value.glossaries.some((g) => g.name.toLowerCase() === title.toLowerCase()))) {
      setError("새 이름을 입력하거나 기존 용어집을 선택하세요.");
      return;
    }
    if (
      !row.original.includes(heard) ||
      ![korean, english, heard].every((s) => s.length && [...s].length <= 48 && !/[|,\r\n]/.test(s))
    ) {
      setError("원문에 있는 표현과 한영 표기를 각각 48자 이내로 입력하세요. 쉼표와 |는 사용할 수 없습니다.");
      return;
    }
    const aliases = [korean, english].includes(heard) ? [] : [heard];
    const candidate = { korean, english, aliases, caption: row };
    const merged = addGlossaryCandidates(item?.text ?? "", item?.evidence, [candidate], source);
    if (merged.text.length > 4000) {
      setError("용어집이 길어졌습니다. 새 용어집을 만들어 주세요.");
      return;
    }
    setWorking(true);
    setError("");
    try {
      const text = [korean, english, ...aliases].join(" | ");
      const corrected = await invoke<string>("preview_caption_term", {
        text,
        original: row.original,
        heard,
        direction: row.direction,
      });
      if (source)
        await invoke("validate_library_glossary_evidence", {
          ...source,
          candidates: [{ korean, english, aliases, sequence: row.sequence }],
          glossaryText: merged.text,
        });
      else await invoke("validate_live_glossary", { text: merged.text });
      if (!dialog.current?.open) return;
      if (value !== latest.current) throw new Error("용어집이 변경됐습니다. 다시 확인하세요.");
      if (!preview) {
        setPreview(corrected);
        return;
      }
      const updated = {
        ...item,
        ...merged,
        id: item?.id ?? crypto.getRandomValues(new Uint32Array(4)).join("-"),
        name: title,
      };
      const next = {
        selected: updated.id,
        glossaries: item
          ? value.glossaries.map((g) => (g.id === updated.id ? updated : g))
          : [...value.glossaries, updated],
      };
      persistGlossaries(next);
      onChange(next);
      dialog.current.close();
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setWorking(false);
    }
  }
  return (
    <dialog
      ref={dialog}
      className="live-glossary-dialog quick-term"
      onClose={close}
      aria-labelledby="term-title"
      onCancel={(e) => {
        if (working) e.preventDefault();
      }}
    >
      <form
        onSubmit={submit}
        onChange={() => {
          setPreview("");
          setError("");
        }}
      >
        <h2 id="term-title">자막에서 용어 등록</h2>
        <p className="term-source">{row.original}</p>
        <fieldset disabled={working}>
          <label>
            인식된 표현
            <input
              value={alias}
              required
              maxLength={48}
              placeholder="예: 딥 식"
              onChange={(e) => setAlias(e.target.value)}
            />
          </label>
          <div className="term-pair">
            <label>
              한국어 표기
              <input
                value={ko}
                required
                maxLength={48}
                placeholder="딥시크"
                onChange={(e) => setKo(e.target.value)}
              />
            </label>
            <label>
              영어 표기
              <input
                value={en}
                required
                maxLength={48}
                placeholder="DeepSeek"
                onChange={(e) => setEn(e.target.value)}
              />
            </label>
          </div>
          <label>
            저장할 용어집
            <select value={destination} onChange={(e) => setDestination(e.target.value)}>
              <option value="">새 용어집</option>
              {value.glossaries.map((g) => (
                <option key={g.id} value={g.id}>
                  {g.name}
                </option>
              ))}
            </select>
          </label>
          {!destination && (
            <label>
              용어집 이름
              <input
                value={name}
                required
                maxLength={50}
                placeholder="개인 사전 또는 프로젝트명"
                onChange={(e) => setName(e.target.value)}
              />
            </label>
          )}
        </fieldset>
        {preview && (
          <p role="status" className="term-preview">
            교정 예시 · {preview}
          </p>
        )}
        <small>
          저장하면 다음 자막 세션에 이 용어집이 선택됩니다. 기존 기록은 유지되며 정밀 번역에도 적용할 수 있습니다.
        </small>
        {error && (
          <p className="error" role="alert">
            {error}
          </p>
        )}
        <div className="live-glossary-actions">
          <button type="button" className="minor" disabled={working} onClick={() => dialog.current?.close()}>
            취소
          </button>
          <button type="submit" className="primary" disabled={working || disabled}>
            {preview ? "용어 저장" : "교정 미리보기"}
          </button>
        </div>
      </form>
    </dialog>
  );
}
