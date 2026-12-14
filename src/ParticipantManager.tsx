import { invoke } from "@tauri-apps/api/core";
import { useMemo, useState, useRef } from "react";
import { LibraryDialog } from "./LibraryTools";
import { captionTimestamp, inputLabel, type Row } from "./LiveCaptionHistory";
import { personLabel, type Participant, type Roster, type LibrarySelection } from "./library";
import "./participants.css";

const blank = { id: "", name: "", role: "", organization: "" };
const pageSize = 32;

type Props = LibrarySelection & { rows: Row[]; roster: Roster; close: () => void; saved: (roster: Roster) => void };

export default function ParticipantManager({ number, revision, rows, roster, close, saved }: Props) {
  const [people, setPeople] = useState(roster.people);
  const [assignments, setAssignments] = useState(roster.assignments);
  const [person, setPerson] = useState<Participant>(blank);
  const [selected, pick] = useState(new Set<number>());
  const [target, setTarget] = useState("");
  const [filter, setFilter] = useState("");
  const [input, setInput] = useState("");
  const [search, setSearch] = useState("");
  const [page, setPage] = useState(0);
  const [remove, confirmRemove] = useState("");
  const [discard, confirmDiscard] = useState(false);
  const [error, fail] = useState("");
  const [busy, setBusy] = useState(false);
  const [status, notify] = useState("");
  const name = useRef<HTMLInputElement>(null);
  const dirty = people !== roster.people || assignments !== roster.assignments;
  const typing = Object.values(person).some(Boolean);
  const names = useMemo(() => new Map(people.map((p) => [p.id, personLabel(p)])), [people]);
  const counts = useMemo(() => {
    const totals = new Map<string, number>();
    for (const id of Object.values(assignments)) totals.set(id, (totals.get(id) ?? 0) + 1);
    return totals;
  }, [assignments]);
  const matches = useMemo(() => {
    const q = search.trim().toLowerCase();
    return rows.filter((r) => {
      const who = assignments[r.sequence];
      if (input && r.input !== input) return false;
      if (filter === ":unassigned" ? !!who : filter && who !== filter) return false;
      return (
        !q ||
        [String(r.sequence), r.original, r.translation, names.get(who)].some((v) => v?.toLowerCase().includes(q))
      );
    });
  }, [rows, assignments, filter, input, search, names]);
  const last = Math.max(0, Math.ceil(matches.length / pageSize) - 1);
  const at = Math.min(page, last);
  const all = matches.length > 0 && matches.every((row) => selected.has(row.sequence));
  function resetSelection() {
    pick(new Set());
    setPage(0);
    notify("");
    fail("");
  }
  function dismiss() {
    if (busy) return;
    if (dirty || typing) confirmDiscard(true);
    else close();
  }
  function update() {
    const clean = {
      id: person.id || crypto.getRandomValues(new Uint32Array(4)).join("-"),
      name: person.name.trim(),
      role: person.role.trim(),
      organization: person.organization.trim(),
    };
    if (!clean.name) {
      fail("이름을 입력하세요.");
      return;
    }
    if (people.some((p) => p.id !== clean.id && personLabel(p) === personLabel(clean))) {
      fail("같은 표시 이름이 있습니다. 동명이인은 직책이나 소속으로 구분하세요.");
      return;
    }
    const next = person.id ? people.map((p) => (p.id === person.id ? clean : p)) : [...people, clean];
    if (next.length > 500 || next.map((p) => p.name).join(", ").length > 4000) {
      fail("참석자 수나 전체 이름 길이를 줄여 주세요.");
      return;
    }
    resetSelection();
    setPeople(next);
    setPerson(blank);
    setTarget(clean.id);
    fail("");
    notify(clean.name + " · 저장 전");
    confirmDiscard(false);
  }
  function forget(id: string) {
    setPeople(people.filter((p) => p.id !== id));
    setAssignments(Object.fromEntries(Object.entries(assignments).filter(([, who]) => who !== id)));
    if (target === id) setTarget("");
    if (filter === id) setFilter("");
    resetSelection();
    confirmRemove("");
  }
  function assign(ids: number[], who: string) {
    const next = { ...assignments };
    ids.forEach((n) => {
      if (who) next[n] = who;
      else delete next[n];
    });
    setAssignments(next);
    pick(new Set());
    fail("");
    notify(ids.length + "줄 " + (who ? "지정" : "해제") + " · 저장 전");
  }
  async function submit() {
    if (!dirty || typing || busy) return;
    setBusy(true);
    fail("");
    try {
      const result = await invoke<Roster>("save_caption_roster", {
        number,
        revision,
        roster: { version: roster.version, people, assignments },
      });
      saved(result);
    } catch (e) {
      fail(String(e));
    } finally {
      setBusy(false);
    }
  }
  const choices = people.map((p) => (
    <option key={p.id} value={p.id}>
      {personLabel(p)}
    </option>
  ));
  return (
    <LibraryDialog title="참석자와 발언자" close={dismiss}>
      <div className="participants">
        <p className="model">마이크와 시스템 소리는 입력 경로입니다. 누가 말했는지 확인한 뒤 지정하세요.</p>
        <fieldset disabled={busy} className="people-layout">
          <section className="people-directory">
            <h3>
              참석자 <span>{people.length}명</span>
            </h3>
            <form
              onSubmit={(e) => {
                e.preventDefault();
                update();
              }}
            >
              <label>
                이름
                <input
                  ref={name}
                  aria-label="참석자 이름"
                  value={person.name}
                  required
                  maxLength={80}
                  placeholder="이름 또는 별칭"
                  onChange={(e) => setPerson({ ...person, name: e.target.value })}
                />
              </label>
              <div className="people-role">
                <label>
                  직책
                  <input
                    value={person.role}
                    maxLength={80}
                    placeholder="선택"
                    onChange={(e) => setPerson({ ...person, role: e.target.value })}
                  />
                </label>
                <label>
                  소속
                  <input
                    value={person.organization}
                    maxLength={80}
                    placeholder="선택"
                    onChange={(e) => setPerson({ ...person, organization: e.target.value })}
                  />
                </label>
              </div>
              <div className="people-buttons">
                <button className="primary" disabled={!person.name.trim() || !!remove}>
                  {person.id ? "수정 적용" : "참석자 추가"}
                </button>
                {typing && (
                  <button
                    type="button"
                    className="minor"
                    onClick={() => {
                      setPerson(blank);
                      fail("");
                    }}
                  >
                    입력 취소
                  </button>
                )}
              </div>
            </form>
            <div className="people-list">
              {!people.length && <p className="model">먼저 한 명을 추가하세요. 회의마다 명단을 따로 저장합니다.</p>}
              {people.map((p) => (
                <article key={p.id}>
                  <strong>{p.name}</strong> · {counts.get(p.id) ?? 0}줄
                  <div className="model">{[p.role, p.organization].filter(Boolean).join(" · ")}</div>
                  {remove === p.id ? (
                    <>
                      <p>명단에서 빼고 이 사람의 발언 지정을 해제할까요?</p>
                      <div className="people-buttons">
                        <button className="danger" onClick={() => forget(p.id)}>
                          삭제 확인
                        </button>
                        <button className="minor" onClick={() => confirmRemove("")}>
                          취소
                        </button>
                      </div>
                    </>
                  ) : (
                    <div className="people-buttons">
                      <button
                        className="minor"
                        disabled={typing || !!remove}
                        aria-label={personLabel(p) + " 수정"}
                        onClick={() => {
                          setPerson(p);
                          name.current?.focus();
                        }}
                      >
                        수정
                      </button>
                      <button
                        className="minor"
                        aria-label={personLabel(p) + " 삭제"}
                        disabled={typing || !!remove}
                        onClick={() => confirmRemove(p.id)}
                      >
                        삭제
                      </button>
                    </div>
                  )}
                </article>
              ))}
            </div>
          </section>
          <section className="people-captions">
            <h3>
              발언{" "}
              <span>
                {matches.length} / {rows.length}줄
              </span>
            </h3>
            <div className="people-filter">
              <input
                type="search"
                aria-label="발언자와 자막 검색"
                placeholder="이름·순번·원문·번역 검색"
                value={search}
                onChange={(e) => {
                  setSearch(e.target.value);
                  resetSelection();
                }}
              />
              <select
                aria-label="발언 입력 필터"
                value={input}
                onChange={(e) => {
                  setInput(e.target.value);
                  resetSelection();
                }}
              >
                <option value="">모든 입력</option>
                <option value="microphone">마이크</option>
                <option value="system">시스템 소리</option>
              </select>
              <select
                aria-label="발언자 필터"
                value={filter}
                onChange={(e) => {
                  setFilter(e.target.value);
                  resetSelection();
                }}
              >
                <option value="">모든 발언자</option>
                <option value=":unassigned">미지정</option>
                {choices}
              </select>
            </div>
            <div className="people-bulk">
              <label>
                <input
                  type="checkbox"
                  checked={all}
                  disabled={!matches.length}
                  onChange={() => pick(all ? new Set() : new Set(matches.map((r) => r.sequence)))}
                />{" "}
                검색 결과 전체 ({matches.length})
              </label>
              <select aria-label="선택한 줄의 발언자" value={target} onChange={(e) => setTarget(e.target.value)}>
                <option value="">지정 해제</option>
                {choices}
              </select>
              <button className="minor" disabled={!selected.size} onClick={() => assign([...selected], target)}>
                선택 {selected.size}줄 {target ? "지정" : "해제"}
              </button>
            </div>
            <div className="people-rows" key={at + "-" + input + "-" + filter + "-" + search}>
              {!matches.length && <p className="model">일치하는 발언이 없습니다. 검색어나 필터를 바꿔 보세요.</p>}
              {matches.slice(at * pageSize, (at + 1) * pageSize).map((r) => {
                const n = r.sequence;
                return (
                  <div className="people-row" key={n} data-picked={selected.has(n)}>
                    <input
                      type="checkbox"
                      aria-label={"발언 " + n + " 일괄 선택"}
                      checked={selected.has(n)}
                      onChange={() => {
                        const next = new Set(selected);
                        if (!next.delete(n)) next.add(n);
                        pick(next);
                      }}
                    />
                    <div>
                      <small>
                        {n} · {captionTimestamp(r.end_ms ?? 0)} · {r.input ? inputLabel[r.input] : "입력 미상"}
                      </small>
                      <p>{r.original}</p>
                      {r.translation && <p className="model">{r.translation}</p>}
                    </div>
                    <select
                      aria-label={"발언 " + n + " 발언자"}
                      value={assignments[n] ?? ""}
                      onChange={(e) => assign([n], e.target.value)}
                    >
                      <option value="">미지정</option>
                      {choices}
                    </select>
                  </div>
                );
              })}
            </div>
            {last > 0 && (
              <div className="people-pager">
                <button className="minor" disabled={!at} onClick={() => setPage(at - 1)}>
                  이전
                </button>
                <span>
                  {at + 1} / {last + 1}
                </span>
                <button className="minor" disabled={at === last} onClick={() => setPage(at + 1)}>
                  다음
                </button>
              </div>
            )}
          </section>
        </fieldset>
        {error && (
          <p className="error" role="alert">
            {error}
          </p>
        )}
        <footer className="people-footer">
          {discard ? (
            <>
              <span>저장하지 않은 변경을 버릴까요?</span>
              <button className="minor" onClick={() => confirmDiscard(false)}>
                계속 편집
              </button>
              <button className="danger" onClick={close}>
                버리기
              </button>
            </>
          ) : (
            <>
              <span role="status">
                {typing
                  ? "참석자 입력을 적용하거나 취소하세요."
                  : status || "자막 내보내기에 발언자 정보가 포함됩니다. 에이전트 공유 시 이름을 따로 선택하세요."}
              </span>
              <button
                className="primary"
                disabled={busy || !dirty || typing || !!remove}
                onClick={() => void submit()}
              >
                {busy ? "저장 중…" : "변경 저장"}
              </button>
            </>
          )}
        </footer>
      </div>
    </LibraryDialog>
  );
}
