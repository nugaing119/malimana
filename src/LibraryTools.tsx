import { invoke } from "@tauri-apps/api/core";
import { useEffect, useRef, useState, type ReactNode } from "react";
import { documentNames, type DocumentType } from "./document-types";
import type { LibrarySelection, Labels } from "./library";
import "./library-tools.css";

export function LibraryDialog({ title, children, close }: { title: string; children: ReactNode; close: () => void }) {
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const el = ref.current!;
    el.showModal();
    return () => el.close();
  }, []);
  return (
    <dialog
      ref={ref}
      aria-label={title}
      className="library-dialog"
      onCancel={(e) => {
        e.preventDefault();
        close();
      }}
    >
      <header>
        <h2>{title}</h2>
        <button className="minor" onClick={close}>
          닫기
        </button>
      </header>
      {children}
    </dialog>
  );
}

const statusOptions = { "":"모든 상태", captions:"자막만 저장", waiting:"작성 대기", arrived:"초안 도착", completed:"문서 완료" };
export type Criteria = {
  folder: string; tag: string; favorite: boolean; from: string; to: string;
  document_status: keyof typeof statusOptions; document_type: DocumentType | null;
};
export const emptyFilter: Criteria = {
  folder:"", tag:"", favorite:false, from:"", to:"", document_status:"", document_type:null,
};

export function LibraryFilters({
  value,
  change,
  apply,
  reset,
}: {
  value: Criteria;
  change: (c: Criteria) => void;
  apply: (c: Criteria) => void;
  reset: () => void;
}) {
  const {document_status, document_type, ...other} = value;
  const active = Object.values(other).some(Boolean);
  return <>
    <div className="library-document-filters">
      <label>문서 상태
        <select aria-label="문서 상태" value={document_status} onChange={e=>{
          const status = e.target.value as Criteria["document_status"];
          apply({...value,document_status:status,document_type:status==="captions" ? null : document_type});
        }}>
          {Object.entries(statusOptions).map(([key,label])=><option key={key} value={key}>{label}</option>)}
        </select>
      </label>
      <label>문서 유형
        <select aria-label="문서 유형" disabled={document_status==="captions"} value={document_type??""}
          onChange={e=>apply({...value,document_type:(e.target.value || null) as DocumentType | null})}>
          <option value="">모든 유형</option>
          {Object.entries(documentNames).map(([key,label])=><option key={key} value={key}>{label}</option>)}
        </select>
      </label>
      <button type="button" className="minor" onClick={reset} title="검색어와 필터를 모두 지웁니다">필터 초기화</button>
    </div>
    <details className="archive-filters">
      <summary>분류와 날짜{active ? " · 조건 선택됨" : ""}</summary>
      <div className="document-row">
        {(["folder", "tag", "from", "to"] as const).map((key, i) => (
          <label key={key}>
            {["폴더", "태그", "시작일", "종료일"][i]}
            <input
              form="library-query"
              type={i < 2 ? "text" : "date"}
              maxLength={80}
              min={key === "to" ? value.from : undefined}
              value={value[key]}
              onChange={(e) => change({ ...value, [key]: e.target.value })}
            />
          </label>
        ))}
        <label>
          <input
            type="checkbox"
            checked={value.favorite}
            onChange={(e) => change({ ...value, favorite: e.target.checked })}
          />{" "}
          즐겨찾기
        </label>
        <button className="minor" form="library-query">
          필터 적용
        </button>
      </div>
      <p className="model">폴더와 태그는 정확한 이름으로 찾습니다. 회의 날짜가 없으면 저장일을 사용합니다.</p>
    </details>
  </>;
}

export function RecordLabels({
  number,
  revision,
  refresh,
  disabled,
}: LibrarySelection & { refresh: () => void; disabled: boolean }) {
  const [labels, set] = useState<Labels>();
  const dirty = useRef(false);
  const [tags, changeTags] = useState("");
  const [status, message] = useState("");
  const [busy, wait] = useState(false);
  useEffect(() => {
    let active = true;
    invoke<Labels>("record_labels", { number, revision })
      .then((value) => {
        if (active && !dirty.current) {
          set(value);
          changeTags(value.tags.join(", "));
        }
      })
      .catch((e) => {
        if (active) message(String(e));
      });
    return () => {
      active = false;
    };
  }, [number, revision]);
  async function save() {
    if (!labels) return;
    wait(true);
    message("");
    const updated = {
      ...labels,
      folder: labels.folder.trim(),
      tags: [
        ...new Set(
          tags
            .split(",")
            .map((t) => t.trim())
            .filter(Boolean),
        ),
      ],
    };
    try {
      await invoke("label_record", { number, revision, labels: updated });
      dirty.current = false;
      set(updated);
      changeTags(updated.tags.join(", "));
      message("분류를 저장했습니다.");
      refresh();
    } catch (e) {
      message(String(e));
    } finally {
      wait(false);
    }
  }
  return (
    <details className="library-tool-panel record-labels">
      <summary>
        {labels?.favorite ? "★ " : ""}
        {labels?.folder || "폴더 · 태그 · 즐겨찾기"}
      </summary>
      {labels && (
        <fieldset
          disabled={busy || disabled}
          onChange={() => {
            dirty.current = true;
            message("");
          }}
        >
          <label>
            폴더
            <input
              value={labels.folder}
              maxLength={80}
              onChange={(e) => set({ ...labels, folder: e.target.value })}
            />
          </label>
          <label>
            태그 (쉼표로 구분)
            <input value={tags} onChange={(e) => changeTags(e.target.value)} />
          </label>
          <label>
            <input
              type="checkbox"
              checked={labels.favorite}
              onChange={(e) => set({ ...labels, favorite: e.target.checked })}
            />{" "}
            즐겨찾기
          </label>
          <button className="minor" onClick={() => void save()}>
            분류 저장
          </button>
        </fieldset>
      )}
      {status && <p role="status">{status}</p>}
    </details>
  );
}

type Trash = { number: number; title: string; deleted_at: number };
export function LibraryMaintenance({
  refresh,
  restore,
  blocked,
}: {
  refresh: () => void;
  restore: (n: number) => void;
  blocked: boolean;
}) {
  const [mode, show] = useState("");
  const [items, list] = useState<Trash[]>([]);
  const [confirm, ask] = useState<number>();
  const [status, message] = useState("");
  const [busy, wait] = useState(false);
  async function run(action: string, number?: number) {
    wait(true);
    message("");
    ask(undefined);
    try {
      if (action === "backup_library") {
        if (await invoke(action)) message("보관함 백업을 저장했습니다.");
      } else if (action === "import_library") {
        const result = await invoke<{ added: number; skipped: number } | null>(action);
        if (result) {
          message("복원 " + result.added + "건 · 기존 기록 건너뜀 " + result.skipped + "건");
          refresh();
        }
      } else {
        if (number !== undefined) {
          await invoke(action, { number });
          if (action === "restore_trash") {
            restore(number);
            message("보관함으로 복원했습니다.");
          } else message("휴지통에서 영구 삭제했습니다.");
          refresh();
        }
        list(await invoke<Trash[]>("list_trash"));
      }
    } catch (e) {
      message(String(e));
    } finally {
      wait(false);
    }
  }
  return (
    <>
      <button
        className="minor"
        onClick={() => {
          show("휴지통");
          list([]);
          void run("list_trash");
        }}
      >
        휴지통
      </button>
      <button
        className="minor"
        onClick={() => {
          show("백업과 복원");
          message("");
        }}
      >
        백업과 복원
      </button>
      {mode && (
        <LibraryDialog
          title={mode}
          close={() => {
            if (!busy) show("");
          }}
        >
          {mode === "휴지통" ? (
            <>
              <p className="model">
                영구 삭제하면 보관함 자막과 참석자·발언자 정보, 교정 이력, 정밀본, 저장 문서 전체를 잃습니다. 별도의 자막 기록은 유지됩니다.
              </p>
              {!items.length && !busy && !status && <p>휴지통이 비었습니다.</p>}
              {items.map((row) => (
                <section className="note-entry" key={row.number}>
                  <strong>
                    #{row.number} {row.title}
                  </strong>
                  <p className="model">{new Date(row.deleted_at).toLocaleString("ko-KR")} 삭제</p>
                  <div className="library-detail-actions">
                    {confirm === row.number ? (
                      <>
                        <button
                          className="danger"
                          disabled={busy}
                          onClick={() => void run("purge_trash", row.number)}
                        >
                          영구 삭제 확인
                        </button>
                        <button className="minor" onClick={() => ask(undefined)}>
                          취소
                        </button>
                      </>
                    ) : (
                      <>
                        <button
                          className="minor"
                          disabled={busy || blocked}
                          title={blocked?"실시간 자막이나 후처리가 끝나면 복원할 수 있습니다.":undefined}
                          onClick={() => void run("restore_trash", row.number)}
                        >
                          보관함으로 복원
                        </button>
                        <button className="minor" disabled={busy} onClick={() => ask(row.number)}>
                          영구 삭제
                        </button>
                      </>
                    )}
                  </div>
                </section>
              ))}
            </>
          ) : (
            <>
              <p>
                휴지통을 포함한 보관함 자막, 참석자와 발언자 정보, 교정 이전의 표현과 이력, 정밀본, 저장 문서 이력과 분류를 암호화하지 않은 JSON 파일로 저장합니다.
                접근이 제한된 곳에 보관하세요.
              </p>
              <p>
                복원하면 기존 회의는 그대로 두고 새 회의만 추가합니다. 번호가 겹치면 새 번호를 붙입니다. 공유 권한과
                설정은 복원하지 않습니다.
              </p>
              {blocked && <p>실시간 자막이나 후처리가 끝나면 사용할 수 있습니다.</p>}
              <div className="library-detail-actions">
                <button className="minor" disabled={busy || blocked} onClick={() => void run("backup_library")}>
                  백업 저장
                </button>
                <button className="minor" disabled={busy || blocked} onClick={() => void run("import_library")}>
                  백업에서 복원
                </button>
              </div>
            </>
          )}
          <p role="status">{busy ? "처리 중…" : status}</p>
        </LibraryDialog>
      )}
    </>
  );
}
