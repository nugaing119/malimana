import { LibraryDocumentStatus, useListDraft } from "./LibraryDocumentStatus";
import type { Status as CodexStatus } from "./CodexConnection";
import { AgentShare } from "./AgentShare";
import { CaptionTerms, EditLineContext } from "./CaptionTerms";
import { ComparisonContext, CaptionRefinements, type Comparison } from "./CaptionRefinements";
import { LibraryMinutes } from "./MeetingEditor";
import { emptyFilter, LibraryFilters, LibraryMaintenance, RecordLabels, type Criteria } from "./LibraryTools";
import { type Meetings } from "./MeetingTools";
import { invoke } from "@tauri-apps/api/core";
import { lazy, Suspense, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type FormEvent, type RefObject } from "react";
import { CaptionTransferScope, CopyCaptions, directionLabels, historyEngineLabel, savedCaptionRows, SavedCaptionReader, sourceLabel, useCaptionInputs } from "./LiveCaptionHistory";
import { LibraryCitationOpen } from "./LibraryCitationOpen";
import { LibraryExport } from "./LibraryExport";
import { whisperTranslatorLabel } from "./whisper-translation";
import { LibraryGlossaryReview } from "./LibraryGlossaryReview";
import { captionHitId, LibraryCaptionResults, useLibraryCaptionSearch, type CaptionLookup } from "./LibraryCaptionSearch";
import { useMeetingGlossary } from "./useMeetingGlossary";
import type { GlossarySettings } from "./LiveGlossary";
import { personLabel, type LibraryRequest as OpenRequest, type LibraryDestination, type Roster, libraryNumber, type LibraryCitation, type LibraryConnection, type LibraryDetails, type LibraryItem, type AgentSelection, type SharedSelection, type LibrarySelection } from "./library";

const ParticipantManager=lazy(()=>import("./ParticipantManager"));
const CaptionEditor=lazy(()=>import("./CaptionEditor"));

type Cursor = Pick<LibraryItem, "created_at" | "number">;
type TitleEdit = { number: number; title: string };
type DetailError = { number: number; area: "sharing" | "management"; message: string };
type CaptionTarget = { query?: string; sequence: number; revision: number; citedRevision?: number; citedCorrection?: number };

export function LibraryPanel({
  meetings, liveBusy,
  active, generation, openRequest, scrollContainer, restEnabled, mcpEnabled, restShared, mcpShared, refreshMcp, sharing, onShare, onChange, onRemoved, onRestored, onOpenSettings, onOpenLive,
  glossaries, onGlossariesChange,
}: {
  meetings: Meetings;
  liveBusy: boolean;
  active: boolean;
  generation: number;
  openRequest: OpenRequest | null;
  scrollContainer: RefObject<HTMLDivElement | null>;
  restEnabled: boolean;
  mcpEnabled: boolean;
  restShared?: SharedSelection | null;
  mcpShared?: CodexStatus["shared_library"];
  refreshMcp: () => Promise<void>;
  sharing: boolean;
  onShare: (connection: LibraryConnection, selection: AgentSelection | null) => Promise<void>;
  onChange: () => void;
  onRestored: (number: number) => void;
  onRemoved: (number: number) => void;
  onOpenSettings?: () => void;
  onOpenLive: () => void;
  glossaries: GlossarySettings;
  onGlossariesChange: (settings: GlossarySettings) => void;
}) {
  const [jump, setJump] = useState(0);
  const [filter, setFilter] = useState(emptyFilter);
  const searchForm = useRef<HTMLFormElement>(null);
  const [search, setSearch] = useState("");
  const [searchScope, setSearchScope] = useState<"records" | "captions" | "minutes" | "refined">("records");
  const [lookup, setLookup] = useState<{ query: string; cursor: Cursor | null; filter?: Criteria & {scope:string} }>({ query: "", cursor: null });
  const [captionLookup, setCaptionLookup] = useState<CaptionLookup | null>(null);
  const previousLookup = useRef<typeof lookup | null>(null);
  const loadedThrough = useRef<Cursor | null>(null);
  const [items, setItems] = useState<LibraryItem[]>([]);
  const [listRefresh, setListRefresh] = useState(0);
  const [more, setMore] = useState(false);
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [detailError, setDetailError] = useState<DetailError | null>(null);
  const [comparison, setComparison] = useState<Comparison | null>(null);
  const [details, setDetails] = useState<LibraryDetails | null>(null);
  const [editLine, setEditLine] = useState<number | "quality">();
  const [destination, setDestination] = useState<LibraryDestination>();
  const [correction,setCorrection]=useState(0);
  const [captionTarget, setCaptionTarget] = useState<CaptionTarget>();
  const [includeCopySource, setIncludeCopySource] = useState(false);
  const [expectedCopyRevision, setExpectedCopyRevision] = useState<LibrarySelection>();
  const [editing, setEditing] = useState<TitleEdit | null>(null);
  const [confirmRemoval, setConfirmRemoval] = useState(false);
  const detailsRef = useRef(details);
  const citationOpenRef = useRef(false);
  const sharingPanel = useRef<HTMLElement>(null);
  const detailTitle = useRef<HTMLHeadingElement>(null);
  const evidenceDestination = useRef<HTMLSpanElement>(null);
  const citationDestination = useRef<HTMLSpanElement>(null);
  const listTitle = useRef<HTMLHeadingElement>(null);
  const listRows = useRef<HTMLUListElement>(null);
  const listPosition = useRef<{ top: number; anchor?: { id: string; offset: number } }>({ top: 0 });
  const requestedFocus = useRef<"detail" | "list" | null>(null);
  const firstNewCaption = useRef<number | null>(null);
  const handledRequest = useRef<OpenRequest | null>(null);
  // A mutation can finish after the user opens another saved item.
  const operationVersion = useRef(0);
  const openedFromCitation = captionTarget?.citedRevision !== undefined;
  detailsRef.current = details;
  citationOpenRef.current = openedFromCitation;
  const session = details?.session;
  const [roster,setRoster]=useState<Roster>();
  const [rosterFailed, setRosterFailed] = useState(false);
  const [managePeople,showPeople]=useState(false);
  const readyForRoster=active&&!liveBusy&&!!session?.finished_at;
  const rows = useMemo(() => {
    const list=savedCaptionRows(session);
    if(readyForRoster && roster?.people.length){
      const names=new Map(roster.people.map(p=>[p.id,personLabel(p)]));
      for(const row of list)row.speaker=names.get(roster.assignments[row.sequence]);
    }
    return list;
  }, [session,roster,readyForRoster]);
  const inputs = useCaptionInputs(rows);
  const { changeFilter } = inputs;
  const canCorrect=readyForRoster;
  const number=details?.number;
  const revision=details?.revision;
  const staleShare = !!roster && [restShared, mcpShared].some(share =>
    share && share.number === number && share.revision === revision && share.view &&
    ((share.view.correction && share.view.correction !== correction) ||
      (share.view.speaker_version && share.view.speaker_version !== roster.version)));
  useEffect(() => { if (staleShare) onChange(); }, [staleShare, number, revision]);
  const vocabulary = useMeetingGlossary(number, revision, canCorrect, glossaries);
  const editorBlocked=busy||loading||!!editing||confirmRemoval||!!meetings.job?.running||!vocabulary.ready||vocabulary.saving;
  useEffect(()=>{
    setCorrection(0);
  },[number,revision]);
  useEffect(()=>{
    setEditLine(undefined);
    setRoster(undefined);
    setRosterFailed(false);
    showPeople(false);
  },[number,revision,canCorrect]);
  useEffect(()=>{
    if(!canCorrect||number===undefined||revision===undefined||meetings.job?.running)return;
    let current=true;
    setRosterFailed(false);
    void invoke<number>("caption_edit_version",{number,revision}).then(async v=>{
        if(!current)return;
        setCorrection(v);
        const saved=await invoke<Roster>("caption_roster",{number,revision});
        if(current)setRoster(saved);
      })
      .catch(e=>{if(current){setRosterFailed(true);setError(String(e));}});
    return ()=>{current=false};
  },[number,revision,canCorrect,meetings.job?.running]);
  useEffect(() => {
    if (!destination || !active) return;
    if (destination.panel === "draft" && (!mcpShared || mcpShared.number !== number ||
        mcpShared.revision !== destination.revision)) {
      if (number != null) setDetailError({ number, area:"sharing", message:"공유가 종료됐습니다. 기록과 초안 요청을 확인하세요." });
      setDestination(undefined);
      return;
    }
    if (!canCorrect || revision !== destination.revision || liveBusy) {
      setDestination(undefined);
    } else if (destination.panel === "share" && sharingPanel.current) {
      sharingPanel.current.focus();
      sharingPanel.current.scrollIntoView({block:"nearest"});
      setDestination(undefined);
    } else if (roster && !editorBlocked && destination.panel === "review") {
      setEditLine("quality");
      setDestination(undefined);
    }
  }, [active, destination, canCorrect, number, revision, liveBusy, roster, editorBlocked, mcpShared]);
  const copySource = includeCopySource ? details ?? undefined : undefined;
  const copyLocked = !!copySource && (busy || loading ||
    (expectedCopyRevision?.number === copySource.number && expectedCopyRevision.revision > copySource.revision));
  const applied = captionLookup?.filter ?? lookup.filter;
  const watchDraft = applied?.document_status !== "completed" && !!(applied?.document_status || applied?.document_type);
  const draft = useListDraft(active && !details && (!captionLookup || watchDraft) && mcpEnabled,
    items, mcpShared ?? null, refreshMcp, watchDraft);
  // Do not rescan the archive on each MCP poll. Only a change in membership matters.
  const ticket = watchDraft ? mcpShared?.draft_request : undefined;
  const draftKey = ticket ? ticket.request_id + (ticket.ready ? "-arrived" : "-waiting") : "";
  const captionResults = useLibraryCaptionSearch(captionLookup, active, generation, listRefresh + "/" + draftKey);
  const recordDraftKey = captionLookup ? "" : draftKey;
  const listLoading = captionLookup ? captionResults.loading : loading;
  const currentCitationRevision = details && expectedCopyRevision?.number === details.number
    ? Math.max(expectedCopyRevision.revision, details.revision) : details?.revision;
  const citedSnapshotStale = openedFromCitation && currentCitationRevision !== details?.revision;

  useEffect(() => {
    if (!active) return;
    let current = true;
    setLoading(true);
    setError("");

    // On re-entry refresh the visible date range, including a title being edited on a later page.
    const returning = previousLookup.current === lookup;
    previousLookup.current = lookup;
    const through = returning ? loadedThrough.current : null;
    const start = returning ? null : lookup.cursor;
    if (!returning && !start) {
      loadedThrough.current = null;
      setItems([]);
      setMore(false);
    }

    async function load() {
      let cursor = start;
      const entries: LibraryItem[] = [];
      for (;;) {
        const page = await invoke<LibraryItem[]>("list_library", { query: lookup.query, cursor, filter: lookup.filter });
        if (!current) return;
        entries.push(...page);
        const last = page.at(-1);
        const morePages = page.length === 25;
        if (last && morePages && through && (last.created_at > through.created_at
          || (last.created_at === through.created_at && last.number > through.number))) {
          cursor = { created_at: last.created_at, number: last.number };
          continue;
        }
        loadedThrough.current = last ?? start;
        setItems((previous) => start ? [...previous, ...entries] : entries);
        setMore(morePages);
        const opened = detailsRef.current;
        if (returning && opened) {
          const version = operationVersion.current;
          const selected = entries.find(item => item.number === opened.number)
            ?? (await invoke<LibraryItem[]>("list_library", { query: `#${opened.number}`, cursor: null }))[0];
          if (!current || operationVersion.current !== version || detailsRef.current !== opened) return;
          if (!selected) {
            requestedFocus.current = "list";
            setDetails(null);
            if (citationOpenRef.current) setError("현재 보관함에서 이 기록을 찾을 수 없습니다.");
          }
          else if (selected.revision !== opened.revision) {
            setExpectedCopyRevision({ number: selected.number, revision: selected.revision });
            // Keep the chosen citation snapshot in view until the user opens another version.
            if (citationOpenRef.current) return;
            const latest = await invoke<LibraryDetails>("open_library_live", { number: selected.number });
            if (current && operationVersion.current === version && !citationOpenRef.current) {
              setDetails(previous => previous === opened && previous.revision <= latest.revision ? latest : previous);
            }
          }
        }
        return;
      }
    }
    void load().catch((failure) => {
      if (current) setError(String(failure));
    }).finally(() => {
      if (current) setLoading(false);
    });
    return () => { current = false; };
  }, [active, lookup, generation, listRefresh, recordDraftKey]);

  const resetDetailControls = useCallback(() => {
    setDestination(undefined);
    changeFilter("all");
    setError("");
    setDetailError(null);
    setIncludeCopySource(false);
    setExpectedCopyRevision(undefined);
    setEditing(null);
    setConfirmRemoval(false);
  }, [changeFilter]);

  const open = useCallback(async (number: number, target?: CaptionTarget, request?: LibraryDestination) => {
    const version = ++operationVersion.current;
    setBusy(true);
    resetDetailControls();
    setDetails(null);
    setJump(0);
    setCaptionTarget(undefined);
    try {
      const item = await invoke<LibraryDetails>("open_library_live", { number, revision: target?.revision ?? request?.revision });
      if (operationVersion.current !== version) return;
      if (target && !item.session.captions.some(caption => caption.sequence === target.sequence)) {
        throw new Error("검색한 자막이 기록에 없습니다. 다시 검색해 주세요.");
      }
      requestedFocus.current = "detail";
      setCaptionTarget(target);
      setDetails(item);
      setDestination(request);
    } catch (failure) {
      if (operationVersion.current === version) {
        requestedFocus.current = "list";
        setError(target ? `${String(failure)} 자막 본문을 다시 검색해 주세요.` : String(failure));
      }
    } finally {
      if (operationVersion.current === version) setBusy(false);
    }
  }, [resetDetailControls]);

  useEffect(() => {
    if (!active || !openRequest || handledRequest.current === openRequest) return;
    handledRequest.current = openRequest;
    if (openRequest.number !== null) {
      void open(openRequest.number, undefined, openRequest.destination);
    } else {
      operationVersion.current++;
      resetDetailControls();
      setBusy(false);
      setJump(0);
      setCaptionTarget(undefined);
      setDetails(null);
      setFilter(emptyFilter);
      setSearchScope("records");
      setSearch("");
      setCaptionLookup(null);
      setLookup({ query: "", cursor: null });
      listPosition.current = { top: 0 };
      requestedFocus.current = "list";
    }
  }, [active, openRequest, open, resetDetailControls]);

  useLayoutEffect(() => {
    const viewport = scrollContainer.current;
    if (!active || !viewport || busy) return;
    if (details && requestedFocus.current === "detail") {
      requestedFocus.current = null;
      viewport.scrollTop = 0;
      (citationDestination.current ?? detailTitle.current)?.focus({ preventScroll: true });
    } else if (!details && !listLoading && requestedFocus.current === "list") {
      requestedFocus.current = null;
      const { top, anchor } = listPosition.current;
      const row = anchor ? document.getElementById(anchor.id) : null;
      const viewportBounds = viewport.getBoundingClientRect();
      viewport.scrollTop = row && anchor
        ? viewport.scrollTop + row.getBoundingClientRect().top - viewportBounds.top
          - Math.min(anchor.offset, Math.max(0, viewport.clientHeight - row.offsetHeight))
        : top;
      listPosition.current = { top: viewport.scrollTop };
      const visibleRow = row ?? Array.from(listRows.current?.querySelectorAll<HTMLButtonElement>(".record-open") ?? [])
        .find(button => {
          const bounds = button.getBoundingClientRect();
          return bounds.bottom > viewportBounds.top && bounds.top < viewportBounds.bottom;
        });
      if (visibleRow) visibleRow.focus({ preventScroll: true });
      else listTitle.current?.focus();
    }
  }, [active, busy, details, listLoading, scrollContainer]);

  useLayoutEffect(() => {
    if (!active || details || listLoading || firstNewCaption.current === null) return;
    const nextHit = captionResults.hits[firstNewCaption.current];
    firstNewCaption.current = null;
    if (nextHit) document.getElementById(captionHitId(nextHit))?.focus();
    else if (!captionResults.next) Array.from(listRows.current?.querySelectorAll<HTMLButtonElement>(".record-open") ?? []).at(-1)?.focus();
  }, [active, details, listLoading, captionResults.hits, captionResults.next]);

  useLayoutEffect(() => {
    const viewport = scrollContainer.current;
    if (!active || details || busy || listLoading || !viewport) return;
    const rememberPosition = () => { listPosition.current.top = viewport.scrollTop; };
    viewport.addEventListener("scroll", rememberPosition);
    return () => viewport.removeEventListener("scroll", rememberPosition);
  }, [active, busy, details, listLoading, scrollContainer]);

  function rememberListPosition(row: HTMLButtonElement) {
    const viewport = scrollContainer.current;
    if (viewport) listPosition.current = {
      top: viewport.scrollTop,
      anchor: { id: row.id, offset: row.getBoundingClientRect().top - viewport.getBoundingClientRect().top },
    };
  }

  function openFromList(number: number, row: HTMLButtonElement, target?: CaptionTarget) {
    rememberListPosition(row);
    void open(number, target);
  }

  function openCitation(snapshot: LibraryDetails, citation: LibraryCitation, opener: HTMLButtonElement) {
    rememberListPosition(opener);
    operationVersion.current++;
    resetDetailControls();
    setBusy(false);
    requestedFocus.current = "detail";
    setCaptionTarget({ sequence: citation.sequence, revision: snapshot.revision, citedRevision: citation.revision, citedCorrection: citation.correction });
    setDetails(snapshot);
  }

  function returnToList() {
    requestedFocus.current = "list";
    setDetails(null);
    setJump(0);
    setCaptionTarget(undefined);
    setEditing(null);
    setConfirmRemoval(false);
    setError("");
  }

  function submitSearch(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    applySearch(filter);
  }

  function applySearch(criteria: Criteria) {
    firstNewCaption.current = null;
    const conditions={...criteria,folder:criteria.folder.trim(),tag:criteria.tag.trim()};
    const query = search.trim();
    setEditing(null);
    setError("");
    if (scrollContainer.current) scrollContainer.current.scrollTop = 0;
    if (searchScope === "captions" && query) {
      setCaptionLookup({ query, cursor: null, filter:conditions });
    } else {
      setCaptionLookup(null);
      setLookup({ query, cursor:null, filter:{...conditions,scope:searchScope==="captions"?"records":searchScope} });
    }
  }

  function refreshList() {
    setLoading(true);
    setListRefresh(current => current + 1);
    onChange();
  }

  async function saveTitle(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!editing?.title.trim() || busy) return;
    setBusy(true);
    setError("");
    setDetailError(null);
    const { number } = editing;
    const editingDetail = details?.number === number;
    const version = ++operationVersion.current;
    try {
      const renamed = await invoke<LibraryItem>("rename_library_item", { number, title: editing.title });
      refreshList();
      if (operationVersion.current !== version) return;
      setEditing(null);
      if (detailsRef.current?.number === number) {
        setExpectedCopyRevision({ number, revision: renamed.revision });
        if (citationOpenRef.current) return;
        const latest = await invoke<LibraryDetails>("open_library_live", { number });
        if (operationVersion.current === version && !citationOpenRef.current) {
          setDetails(previous => previous?.number === latest.number && previous.revision <= latest.revision ? latest : previous);
        }
      }
    } catch (failure) {
      if (operationVersion.current !== version) return;
      if (editingDetail) setDetailError({ number, area: "management", message: String(failure) });
      else setError(String(failure));
    } finally {
      if (operationVersion.current === version) setBusy(false);
    }
  }

  async function remove(number: number) {
    setBusy(true);
    setError("");
    setDetailError(null);
    const version = ++operationVersion.current;
    try {
      await invoke("remove_library_live", { number, revision:details?.revision });
      setItems(current => current.filter(item => item.number !== number));
      onRemoved(number);
      refreshList();
      if (operationVersion.current === version) returnToList();
    } catch (failure) {
      if (operationVersion.current === version) setDetailError({ number, area: "management", message: String(failure) });
    } finally {
      if (operationVersion.current === version) setBusy(false);
    }
  }

  function sharePreparation() {
    if (!session?.finished_at) return "";
    if (liveBusy) return "실시간 자막을 중지한 뒤 교정본과 추가 정보를 확인하세요.";
    if (meetings.job?.running) return "정밀 번역이 끝나면 공유 범위를 확인할 수 있습니다.";
    if (rosterFailed || (vocabulary.error && !vocabulary.ready))
      return "공유 정보를 불러오지 못했습니다. 기록을 다시 여세요.";
    if (!roster || !vocabulary.ready || vocabulary.saving) return "교정본과 발언자, 용어집을 확인하는 중…";
    return "";
  }

  function shareControl(connection: LibraryConnection, enabled: boolean, shared?: SharedSelection | null) {
    if (!details) return null;
    const { number, revision } = details;
    const glossary = vocabulary.ready && !vocabulary.saving && !vocabulary.missing
      ? vocabulary.value.glossaries.find(g => g.id === vocabulary.value.selected) : undefined;
    return <AgentShare key={[connection, number, revision].join("/")} connection={connection}
      target={{ number, revision }} enabled={enabled} shared={shared} sharing={sharing}
      blocked={loading || busy || citedSnapshotStale || !!editing || confirmRemoval}
      preparation={sharePreparation()} missingGlossary={vocabulary.missing} finished={readyForRoster} correction={correction} roster={roster} glossary={glossary}
      submit={selection => {
        setError("");
        setDetailError(null);
        void onShare(connection, selection).catch(failure => {
          if (detailsRef.current?.number === number && detailsRef.current.revision === revision) {
            setDetailError({ number, area: "sharing", message: String(failure) });
          }
        });
      }} />;
  }

  function titleControls(item: LibraryItem) {
    if (editing?.number === item.number) {
      return (
        <form className="library-form" onSubmit={(event) => void saveTitle(event)}>
          <input aria-label="보관함 제목" autoFocus value={editing.title} maxLength={120}
            onChange={(event) => setEditing({ number: item.number, title: event.target.value })} />
          <button className="minor" disabled={busy || !editing.title.trim()}>저장</button>
          <button type="button" className="minor" disabled={busy} onClick={() => setEditing(null)}>취소</button>
        </form>
      );
    }
    return <button className="minor" disabled={loading || busy} onClick={() => {
      setConfirmRemoval(false);
      setEditing({ number: item.number, title: item.title });
    }}>제목 수정</button>;
  }

  return (
    <section className="library-workspace" aria-label="보관함">
      {details ? (
        <header className="library-detail-header">
          <div className="library-detail-heading">
            <h1 className="library-title" ref={detailTitle} tabIndex={-1}><span>{libraryNumber(details.number)}</span> {details.title}</h1>
            <div className="library-detail-actions">
              <button className="minor" disabled={busy} onClick={returnToList}>목록으로</button>
              {titleControls(details)}
              {session?.finished_at&&<button className="minor" disabled={!readyForRoster||editorBlocked||citedSnapshotStale||!roster}
                title={liveBusy?"자막을 종료한 뒤 참석자를 지정하세요.":undefined}
                onClick={()=>showPeople(true)}>참석자와 발언자</button>}
              {session?.finished_at&&<button className="minor" disabled={!canCorrect||editorBlocked||citedSnapshotStale||!rows.length}
                title={liveBusy?"자막을 중지하면 교정할 수 있습니다.":undefined}
                onClick={()=>setEditLine(rows[0].sequence)}>자막 교정</button>}
              <button className="minor library-share-jump" onClick={() => sharingPanel.current?.focus()}>에이전트 공유</button>
            </div>
          </div>
          <p className="record-meta">
            <span>{new Date(details.created_at).toLocaleString("ko-KR")}</span>
            <span>버전 {details.revision}</span>
            <span>{directionLabels[details.session.direction]}</span>
            <span>{details.session.source === "both" ? "마이크 + 시스템 소리" : sourceLabel[details.session.source]}</span>
            {details.session.engine && <span>음성 인식 · {historyEngineLabel[details.session.engine]}</span>}
            {details.session.whisper_translator && <span>번역 · {whisperTranslatorLabel[details.session.whisper_translator]}</span>}
          </p>
          {captionTarget?.citedRevision !== undefined && (captionTarget.citedCorrection || captionTarget.citedRevision !== details.revision || currentCitationRevision !== details.revision) &&
            <p className="model library-citation-note" role="status">
              인용 버전 {captionTarget.citedRevision} / 현재 버전 {currentCitationRevision}
              {captionTarget.citedCorrection && <> · 인용한 교정본 {captionTarget.citedCorrection} · 저장된 원문을 표시합니다. 교정 내용은 해당 발언의 수정 이력에서 확인하세요.</>}
              {currentCitationRevision !== details.revision && ` / 표시 중인 버전 ${details.revision}`}
            </p>}
        </header>
      ) : (
        <div className="heading">
          <h1 ref={listTitle} tabIndex={-1}>보관함</h1>
          <div className="library-list-actions">
            <form ref={searchForm} id="library-query" className="library-form library-search" role="search" aria-label="보관함 검색" onSubmit={submitSearch}>
              <select aria-label="보관함 검색 범위" value={searchScope}
                onChange={event => setSearchScope(event.target.value as typeof searchScope)}>
                <option value="records">번호·제목</option>
                <option value="captions">자막 본문</option>
                <option value="minutes">저장 문서</option>
                <option value="refined">정밀 번역</option>
              </select>
              <input type="search" aria-label={searchScope === "captions" ? "보관함 자막 본문" : searchScope === "minutes" ? "저장 문서 검색" : searchScope === "refined" ? "정밀 번역 검색" : "보관함 번호 또는 제목"}
                placeholder={({records:"번호 또는 제목",captions:"원문 또는 번역",minutes:"최신 문서",refined:"모든 정밀본"})[searchScope]} value={search}
                onChange={(event) => setSearch(event.target.value)} />
              <button className="primary" disabled={busy}>찾기</button>
            </form>
            <LibraryCitationOpen active={active} disabled={busy} onOpen={openCitation} />
          </div>
        </div>
      )}
      {!details && <div className="archive-actions">
        <LibraryFilters value={filter} change={setFilter} apply={criteria=>{
          if(!searchForm.current?.reportValidity()) return;
          setFilter(criteria);
          applySearch(criteria);
        }} reset={()=>{
          firstNewCaption.current=null;
          setEditing(null);
          setError("");
          setSearch(""); setFilter(emptyFilter); setCaptionLookup(null); setSearchScope("records"); setLookup({query:"",cursor:null});
        }}/>
        <LibraryMaintenance refresh={refreshList} restore={onRestored} blocked={liveBusy || !!meetings.job?.running}/>
      </div>}
      {error && <p role="alert" className="error">{error}</p>}
      {!details && draft.current && draft.failed && <p role="alert" className="error">
        초안 상태를 확인하지 못했습니다. <button ref={draft.retryButton} className="minor" onClick={draft.retry}>다시 확인</button>
      </p>}
      {details ? (
        <div className="library-detail">
          {readyForRoster&&roster&&managePeople&&<Suspense fallback={<p role="status">참석자를 여는 중…</p>}>
            <ParticipantManager key={details.number+":"+details.revision} number={details.number} revision={details.revision}
              rows={rows} roster={roster} close={()=>showPeople(false)} saved={data=>{setRoster(data);showPeople(false);}}/>
          </Suspense>}
          {canCorrect&&editLine!==undefined&&rows.length>0&&<Suspense fallback={<p role="status">교정 화면을 여는 중…</p>}>
            <CaptionEditor key={details.number+":"+details.revision} initial={editLine} rows={rows}
              source={{number:details.number,revision:details.revision}} glossaries={vocabulary.value} onGlossariesChange={onGlossariesChange}
              onVersion={setCorrection} close={()=>setEditLine(undefined)} />
          </Suspense>}
          <section className="caption-reader archive-reader" aria-labelledby="archive-reader-title">
            <div className="caption-reader-toolbar">
              <h2 id="archive-reader-title">저장된 자막 <span className="caption-total">전체 {rows.length.toLocaleString()}줄</span></h2>
              <div className="caption-actions">
                <CaptionTransferScope inputs={inputs} forExport />
                <label className="caption-copy-option" title="기록 제목, 번호, 버전과 발언 순번을 모든 자막 복사에 포함합니다.">
                  <input type="checkbox" checked={includeCopySource} onChange={event => setIncludeCopySource(event.target.checked)} />
                  출처 포함
                </label>
                <CopyCaptions rows={inputs.transferRows} input={inputs.transferInput} copySource={copySource} archived copyLocked={copyLocked} />
                <LibraryExport key={`${details.number}:${details.revision}`} item={details}
                  input={inputs.transferInput} count={inputs.transferRows.length} disabled={busy || loading || currentCitationRevision !== details.revision} />
              </div>
            </div>
            {details.session.incomplete && <p className="archive-reader-notice" role="status">일부 음성 구간의 자막을 처리하지 못했습니다.</p>}
            <CaptionTerms key={details.number} source={{ number: details.number, revision: details.revision }}
              value={vocabulary.value} onChange={onGlossariesChange}
              disabled={busy || loading || citedSnapshotStale || !!editing || confirmRemoval}>
              <EditLineContext.Provider value={canCorrect&&!editorBlocked&&!citedSnapshotStale?setEditLine:null}>
              <ComparisonContext.Provider value={comparison?.number === details.number && comparison.revision === details.revision ? comparison : null}>
                <SavedCaptionReader sessionId={details.session.id} archive={details} key={details.number+"-"+jump} inputs={inputs} initialTarget={captionTarget}
                  targetStatusRef={jump ? evidenceDestination : openedFromCitation ? citationDestination : undefined}
                  citationRecord={!busy && !loading && currentCitationRevision === details.revision ? details : undefined}
                  copySource={copySource} copyLocked={copyLocked} />
              </ComparisonContext.Provider>
              </EditLineContext.Provider>
            </CaptionTerms>
          </section>
          <aside className="library-detail-tools" aria-label="보관함 관리">
            <section id="library-agent-sharing" className="library-tool-panel" aria-labelledby="library-sharing-title"
              tabIndex={-1} ref={sharingPanel}>
              <h2 id="library-sharing-title">에이전트 공유</h2>
              <p className="model">MCP로 공유한 뒤 문서 작성을 요청하세요. 원본과 교정본 중 하나를 선택할 수 있습니다.</p>
              {detailError?.number === details.number && detailError.area === "sharing" &&
                <p className="library-action-error error" role="alert">{detailError.message}</p>}
              {shareControl("mcp", mcpEnabled, mcpShared)}
              {shareControl("rest", restEnabled, restShared)}
              {(!restEnabled || !mcpEnabled) && <button className="minor" disabled={busy || !onOpenSettings}
                title={onOpenSettings ? undefined : "자막 세션을 끝내면 연결 설정을 열 수 있습니다."}
                onClick={onOpenSettings}>에이전트 연결 설정</button>}
            </section>
            <CaptionRefinements key={`refine-${details.number}:${details.revision}`} details={details} meetings={meetings}
              vocabulary={vocabulary} onChange={setComparison}
              blocked={liveBusy || busy || loading || currentCitationRevision !== details.revision || !!editing || confirmRemoval}/>
            <LibraryMinutes
              shared={mcpEnabled && mcpShared?.number === details.number && mcpShared.revision === details.revision ? mcpShared : null}
              requestBlocked={!active || sharing || !!editing || !!sharePreparation()}
              onCorrection={setCorrection}
              reviewRequest={active && destination?.panel === "draft" && destination.revision === details.revision
                ? {id:destination.requestId,handled:()=>setDestination(current=>current===destination ? undefined : current)} : undefined}
              requestExport={active && roster && destination?.panel === "export" && destination.revision === details.revision
                ? () => setDestination(undefined) : undefined}
              attendees={roster?.people.map(p=>p.name).join(", ")??""} correction={correction} input={inputs.transferInput} onChange={refreshList} onJump={sequence=>{
              changeFilter("all");
              setCaptionTarget({ sequence, revision:details.revision, citedRevision:captionTarget?.citedRevision });
              setJump(v=>v+1);
              requestAnimationFrame(() => {
                evidenceDestination.current?.focus({preventScroll:true});
                const reader = evidenceDestination.current?.closest(".archive-reader");
                if (reader && getComputedStyle(reader).position !== "sticky") reader.scrollIntoView({block:"start"});
              });
            }} key={`${details.number}:${details.revision}`} details={details} meetings={meetings}
              blocked={liveBusy || busy || loading || currentCitationRevision !== details.revision || confirmRemoval} />
            <RecordLabels key={details.number} number={details.number} revision={details.revision}
              refresh={refreshList} disabled={busy||loading||citedSnapshotStale||confirmRemoval}/>
            <section className="library-tool-panel" aria-labelledby="library-tools-title">
              <h2 id="library-tools-title">자막 관리</h2>
              {detailError?.number === details.number && detailError.area === "management" &&
                <p className="library-action-error error" role="alert">{detailError.message}</p>}
              <div className="library-detail-actions">
                <LibraryGlossaryReview key={`${details.number}:${details.revision}`} item={details} session={details.session}
                  settings={glossaries} onChange={onGlossariesChange} disabled={loading || busy || citedSnapshotStale || !!editing || confirmRemoval} />
                {confirmRemoval ? <div className="library-delete-confirm">
                  <p>자막과 교정 이력, 정밀본, 저장 문서를 휴지통으로 옮길까요? 공유가 중단되며 보관함에서 복원할 수 있습니다.</p>
                  <div className="library-detail-actions">
                    <button className="danger" disabled={busy || (liveBusy && !!session?.finished_at)} onClick={() => void remove(details.number)}>휴지통으로 이동</button>
                    <button className="minor" disabled={busy} onClick={() => setConfirmRemoval(false)}>취소</button>
                  </div>
                </div> : <button className="minor" disabled={busy || !!editing || (liveBusy && !!session?.finished_at)} title={liveBusy && session?.finished_at?"자막 종료 후 이동할 수 있습니다.":undefined} onClick={() => setConfirmRemoval(true)}>보관함에서 삭제</button>}
              </div>
            </section>
          </aside>
        </div>
      ) : captionLookup ? (
        <>
          {(listLoading || busy) && <p role="status">{listLoading ? "자막을 검색하는 중…" : "자막을 여는 중…"}</p>}
          {captionResults.error && <p className="error" role="alert">{captionResults.error}</p>}
          {!listLoading && !busy && !error && !captionResults.error && !captionResults.hits.length && (
            <p className="workspace-empty">원문이나 번역에서 일치하는 자막을 찾지 못했습니다.</p>
          )}
          {captionResults.hits.length > 0 && (
            <LibraryCaptionResults hits={captionResults.hits} busy={listLoading || busy} listRef={listRows}
              onOpen={(hit, button) => openFromList(hit.number, button, {
                query: captionLookup.query, sequence: hit.sequence, revision: hit.revision,
              })} />
          )}
          {captionResults.next && <button className="minor" aria-disabled={listLoading || busy || undefined}
            onClick={() => {
              if (listLoading || busy) return;
              firstNewCaption.current = captionResults.hits.length;
              setCaptionLookup({ ...captionLookup, cursor: captionResults.next });
            }}>더 보기</button>}
        </>
      ) : (
        <>
          {(loading || busy) && <p role="status">불러오는 중…</p>}
          {!loading && !busy && !error && !items.length && (lookup.query || lookup.filter && (lookup.filter.scope!=="records" || Object.values({...lookup.filter,scope:""}).some(Boolean))
            ? <p className="workspace-empty">검색 결과가 없습니다.</p>
            : <div className="workspace-empty archive-empty">
              <p>실시간 자막에서 <strong>보관함에 저장</strong>을 누르면 여기에 나타납니다.</p>
              <button className="minor" onClick={onOpenLive}>실시간 자막 열기</button>
            </div>)}
          {items.length > 0 && <div className="library-ledger">
            <div className="library-columns" aria-hidden="true">
              <span>번호</span><span>제목</span><span>문서 상태</span><span>저장 시각</span>
            </div>
            <ul className="records" ref={listRows} aria-label="저장된 항목">
              {items.map((item) => (
                <li key={item.number}>
                  <button id={`library-item-${item.number}`} className="record-open" disabled={loading || busy}
                    onClick={event => openFromList(item.number, event.currentTarget)}>
                    <span className="library-number">{libraryNumber(item.number)}</span>
                    <strong className="library-item-title">{item.labels?.favorite && "★ "}{item.title}
                      {item.labels && (item.labels.folder || item.labels.tags.length>0) &&
                        <small>{[item.labels.folder, ...item.labels.tags.map(t=>"#"+t)].filter(Boolean).join(" · ")}</small>}
                    </strong>
                    <LibraryDocumentStatus item={item} draft={draft} />
                    <span className="record-meta library-date">{new Date(item.created_at).toLocaleString("ko-KR")}</span>
                  </button>
                  {titleControls(item)}
                </li>
              ))}
            </ul>
          </div>}
          {more && !loading && <button className="minor" disabled={busy} onClick={() => {
            const { number, created_at } = items[items.length - 1];
            setLookup({ ...lookup, cursor: { number, created_at } });
          }}>더 보기</button>}
        </>
      )}
    </section>
  );
}
