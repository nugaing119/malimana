import { APPEARANCE, ProcessingPrivacy, useUpdateProtection } from "./Installation";
import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { createRoot } from "react-dom/client";
import { invoke } from "@tauri-apps/api/core";
import {
  HistoryPanel,
  type Direction,
  type TranslationOutput,
  type SavedTranslation,
} from "./History";
import { CodexConnection, connectionLabel, type Status as CodexStatus, type Approval } from "./CodexConnection";
import { codexRegistration } from "./codex-link";
import { libraryNumber, type LibraryConnection, type LibraryDestination, type LibraryRequest, type AgentSelection, type SharedSelection, sharedScopeLabel } from "./library";
import { LibraryPanel } from "./LibraryPanel";
import { CaptionSetup, shouldShowSetup } from "./CaptionSetup";
import { Recovery, useMeetings, VersionPanel } from "./MeetingTools";
import { HomePanel } from "./HomePanel";
import { ModelGuide } from "./ModelGuide";
import { useModelInstall } from "./useModelInstall";
import { LiveSubtitles, livePhaseLabel, type LiveActivity } from "./LiveSubtitles";
import { loadWhisperTranslator, qwen2bFile, qwen4bFile, whisperTranslatorKey, type WhisperTranslator } from "./whisper-translation";
import { inputLabel } from "./LiveCaptionHistory";
import { loadGlossaries } from "./LiveGlossary";
import { SelectionTranslationSettings } from "./SelectionTranslationSettings";
import { SetupNotice, type LocalModelStatus } from "./SetupNotice";
import { TranslationSpinner } from "./TranslationSpinner";
import { TranslationModels, translationModelRoutes } from "./TranslationModels";
import { OpenAiSettings, type OpenAiStatus } from "./OpenAiSettings";
import "./style.css";

type SharedLibrary = SharedSelection & {
  title: string;
  url: string;
  key: string;
};
type Access = { url: string; key: string; shared_library: SharedLibrary | null };
type McpAccess = CodexStatus & {
  executable: string;
  socket?: string;
  key?: string;
};
type Models = { selected: string | null; text_selected: string | null; available: string[]; runtime_available: boolean };
const workTabs = [
  { view: "home", title: "홈", icon: "M3 10l9-7 9 7M5 9v12h5v-7h4v7h5V9" },
  { view: "translation", title: "번역", icon: "M3 5h11M8.5 3v2M5 7c1 3 3 5 6 7m1-8c-1 4-4 7-8 9M13 20l3.5-9 3.5 9m-5.8-3h4.6" },
  { view: "live", title: "실시간 자막", icon: "M4 5h16a1 1 0 0 1 1 1v10a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V6a1 1 0 0 1 1-1zM7 13h3m2 0h5m-8 7h6" },
  { view: "library", title: "보관함", icon: "M4 5h16l1 4H3zm0 4v10h16V9m-10 4h4" },
  { view: "model-guide", title: "모델 안내", icon: "M12 3l8 4.5v9L12 21l-8-4.5v-9zM4 7.5l8 4.5 8-4.5M12 12v9" },
] as const;
const settingsSections = [
  { id: "settings-models", title: "번역 모델" },
  { id: "settings-selection", title: "드래그 번역" },
  { id: "settings-connections", title: "에이전트 연결" },
  { id: "settings-version", title: "앱 정보" },
] as const;
type SettingsSection = typeof settingsSections[number]["id"];

function focusSettingsSection(id: SettingsSection) {
  const section = document.getElementById(id);
  section?.focus({ preventScroll: true });
  section?.scrollIntoView({ block: "start" });
}

function NavIcon({ path }: { path: string }) {
  return <svg className="nav-icon" viewBox="0 0 24 24" fill="none" stroke="currentColor"
    strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <path d={path} />
  </svg>;
}

type Draft = TranslationOutput & {
  id: string;
  source: string;
  direction: Direction;
  corrected?: string;
  saved?: Pick<
    SavedTranslation,
    "revision" | "created_at" | "updated_at" | "corrected"
  >;
};

function App() {
  const [dark, setDark] = useState(() => {
    try { return localStorage.getItem(APPEARANCE) === "dark"; } catch { return false; }
  });
  useLayoutEffect(() => {
    document.documentElement.dataset.theme = dark ? "dark" : "light";
  }, [dark]);
  const themeButton = <button type="button" className="minor theme-switch" aria-pressed={dark} onClick={() => {
    setDark(!dark);
    try { localStorage.setItem(APPEARANCE, dark ? "light" : "dark"); } catch { /* This session only. */ }
  }}>다크 모드</button>;
  const [direction, setDirection] = useState<Direction>("ko-en");
  const [source, setSource] = useState("");
  const [result, setResult] = useState<Draft | null>(null);
  const [previousEdit, setPreviousEdit] = useState<Draft | null>(null);
  const [pending, setPending] = useState(false);
  const [showSetup, setShowSetup] = useState(shouldShowSetup);
  const [view, setView] = useState<(typeof workTabs)[number]["view"] | "history">(
    showSetup ? "home" : "translation",
  );
  const meetings = useMeetings();
  const [liveActivity, setLiveActivity] = useState<LiveActivity | null>(null);
  const [audioStatus, setAudioStatus] = useState("");
  const liveBusy = liveActivity !== null;
  const [liveOpened, setLiveOpened] = useState(false);
  const [whisperTranslator, setWhisperTranslator] = useState<WhisperTranslator>(loadWhisperTranslator);
  useEffect(() => {
    try { localStorage.setItem(whisperTranslatorKey, whisperTranslator); }
    catch { /* The current session can still use its selection. */ }
  }, [whisperTranslator]);
  const [liveHistoryOpen, setLiveHistoryOpen] = useState(false);
  const [libraryOpened, setLibraryOpened] = useState(false);
  const [libraryFromLive, setLibraryFromLive] = useState(false);
  const [libraryGeneration, setLibraryGeneration] = useState(0);
  const [libraryRequest, setLibraryRequest] = useState<LibraryRequest | null>(null);
  const [removedLibraryNumbers, setRemovedLibraryNumbers] = useState<ReadonlySet<number>>(() => new Set());
  const workspaceScroll = useRef<HTMLDivElement>(null);
  const libraryScroll = useRef<HTMLDivElement>(null);
  const workspaceTitleToFocus = useRef<string | null>(null);
  const [glossaries, setGlossaries] = useState(loadGlossaries);
  const historyOpen = view === "history";
  const [settings, setSettings] = useState(false);
  const [settingsSection, setSettingsSection] = useState<SettingsSection>("settings-models");
  const modelInstaller = useModelInstall((view === "model-guide" || (view === "home" && showSetup)) && !settings);
  const installedModel = modelInstaller.job?.phase === "installed" ? modelInstaller.job.model : undefined;
  const translationInstalled = installedModel === "qwen_2b" || installedModel === "qwen_4b";
  const settingsTitle = useRef<HTMLHeadingElement>(null);
  const settingsOpener = useRef<HTMLElement | null>(null);
  const settingsDestination = useRef<SettingsSection | undefined>(undefined);
  const [saving, setSaving] = useState(false);
  const [models, setModels] = useState<Models | null>(null);
  const modelRefresh = useRef(0);
  const [switching, setSwitching] = useState(false);
  const [modelError, setModelError] = useState("");
  const [error, setError] = useState("");
  const [openai, setOpenAi] = useState<OpenAiStatus["settings"] | null>(null);
  const [openaiPending, setOpenAiPending] = useState(false);
  const [openaiError, setOpenAiError] = useState("");
  const protection=useUpdateProtection(liveBusy||!!meetings.job?.running||saving||pending||switching||openaiPending||modelInstaller.active||modelInstaller.changing,settings&&settingsSection==="settings-version");
  const processingReady = openai !== null && !openaiPending;
  const [access, setAccess] = useState<Access | null>(null);
  const [mcp, setMcp] = useState<McpAccess | null>(null);
  const [changing, setChanging] = useState(false);
  const [apiError, setApiError] = useState("");
  const [copied, setCopied] = useState("");
  const [showKey, setShowKey] = useState(false);
  const [showLibraryKey, setShowLibraryKey] = useState(false);
  const [showMcpConfig, setShowMcpConfig] = useState(false);
  const shared = access?.shared_library;
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const accessQueue = useRef(Promise.resolve());
  const updateConnection = useCallback((connection: "rest" | "mcp", command: string, args?: Record<string, unknown>) => {
    const update = accessQueue.current.then(async () => {
      if (connection === "rest") setAccess(await invoke<Access | null>(command, args));
      else {
        const status=await invoke<McpAccess | null>(command, args);
        if (status?.share_unavailable) throw new Error("공유 상태를 읽지 못했습니다. 잠시 후 다시 확인하세요.");
        setMcp(status);
      }
    });
    accessQueue.current = update.catch(() => {});
    return update;
  }, []);
  const refreshMcp = useCallback(() => updateConnection("mcp", "mcp_status"), [updateConnection]);
  async function approveDraft(request: Approval) {
    setChanging(true);
    try {
      await updateConnection("mcp", "share_and_request_draft", {approval:request});
    } finally {
      setChanging(false);
    }
  }
  const ko = direction === "ko-en";
  const selectedModel = models?.selected ?? null;
  const selectedTextModel = models?.text_selected ?? null;
  const availableModels = models?.available ?? [];
  const missingModel = !!selectedModel && !availableModels.includes(selectedModel);
  const commonModelLabel = missingModel ? null : selectedModel?.replace(/\.gguf$/i, "") ?? null;
  const textModel = selectedTextModel ?? selectedModel;
  const missingTextModel = !!textModel && !availableModels.includes(textModel);
  const unknownModelStatus: LocalModelStatus = modelError ? "unavailable" : "checking";
  const installedModelStatus: LocalModelStatus = models?.runtime_available ? "ready" : "runtime_missing";
  const commonModelStatus = !models ? unknownModelStatus : commonModelLabel ? installedModelStatus : "missing";
  const caption2bStatus = !models ? unknownModelStatus : availableModels.includes(qwen2bFile) ? installedModelStatus : "missing";
  const caption4bStatus = !models ? unknownModelStatus : availableModels.includes(qwen4bFile) ? installedModelStatus : "missing";
  const textModelStatus = !models ? unknownModelStatus : textModel && !missingTextModel ? installedModelStatus : "missing";
  const modelStatus = models ? "로컬 모델 선택 필요" : modelError ? "로컬 모델 확인 실패" : "로컬 모델 확인 중…";
  const routes = translationModelRoutes(
    openai,
    missingTextModel ? "선택 모델 없음" : textModel ? `로컬 ${textModel.replace(/\.gguf$/i, "")}` : modelStatus,
    missingModel ? "선택 모델 없음" : commonModelLabel ? `로컬 ${commonModelLabel}` : modelStatus,
    !!openaiError,
    whisperTranslator,
  );
  const modelOptions = availableModels.map((name) => (
    <option key={name} value={name}>{name.replace(/\.gguf$/i, "")}</option>
  ));
  const count = Array.from(source).length;
  const textSetupNotice = openaiError ? "번역 설정을 확인하지 못했습니다. 설정에서 확인해 주세요."
    : !processingReady ? "번역 설정을 확인하는 중입니다."
    : openai?.text_translation || textModelStatus === "ready" ? null
    : textModelStatus === "checking" ? "설치된 번역 모델을 확인하는 중입니다."
    : textModelStatus === "unavailable" ? "설치된 번역 모델을 읽지 못했습니다."
    : textModelStatus === "runtime_missing" ? "번역 모델을 실행하려면 로컬 번역 실행기를 준비해 주세요."
    : "번역을 시작하려면 설정에서 로컬 번역 모델을 선택해 주세요.";
  const canTranslate = !textSetupNotice && !pending && !saving && !switching && !!source.trim() && count <= 2000;
  const refreshModels = useCallback(async () => {
    const ticket = ++modelRefresh.current;
    try {
      const next = await invoke<Models>("models");
      if (ticket === modelRefresh.current) {
        setModels(next);
        setModelError("");
      }
    } catch (failure) {
      if (ticket === modelRefresh.current) setModelError(String(failure));
    }
  }, []);
  useLayoutEffect(() => {
    if (workspaceTitleToFocus.current) {
      document.getElementById(workspaceTitleToFocus.current)?.focus();
      workspaceTitleToFocus.current = null;
    }
  }, [view, openai, showSetup]);
  useLayoutEffect(() => {
    if (settings) {
      if (settingsDestination.current) focusSettingsSection(settingsDestination.current);
      else settingsTitle.current?.focus();
    } else {
      settingsOpener.current?.focus();
      settingsOpener.current = null;
    }
  }, [settings, settingsSection]);
  useEffect(() => {
    void refreshModels();
    void invoke<OpenAiStatus["settings"]>("openai_preferences")
      .then(setOpenAi)
      .catch((e) => setOpenAiError(String(e)));
    window.addEventListener("focus", refreshModels);
    void updateConnection("rest", "rest_status").catch((e) => setApiError(String(e)));
    void updateConnection("mcp", "mcp_status").catch((e) => setApiError(String(e)));
    return () => {
      window.removeEventListener("focus", refreshModels);
      if (timer.current) clearTimeout(timer.current);
    };
  }, [refreshModels, updateConnection]);
  useEffect(() => {
    if (translationInstalled || modelInstaller.removed) void refreshModels();
  }, [installedModel, refreshModels, translationInstalled, modelInstaller.removed]);
  async function selectModel(scope: "common" | "text", name: string) {
    setSwitching(true);
    setModelError("");
    try {
      if (scope === "text") await invoke("select_text_model", { name: name || null });
      else await invoke("select_model", { name });
      await refreshModels();
    } catch (e) {
      setModelError(String(e));
    } finally {
      setSwitching(false);
    }
  }
  function switchLanguage() {
    setDirection(ko ? "en-ko" : "ko-en");
    if (result) {
      setSource(result.corrected ?? result.translation);
      if (result.corrected !== undefined) setPreviousEdit(result);
    }
    setResult(null);
    setError("");
  }
  async function translate() {
    if (!canTranslate) return;
    setPending(true);
    setError("");
    try {
      const output = await invoke<TranslationOutput>("translate", {
        request: { text: source, direction },
      });
      if (result?.corrected !== undefined) setPreviousEdit(result);
      setResult({ ...output, id: crypto.randomUUID(), source, direction });
    } catch (e) {
      setError(String(e));
    } finally {
      setPending(false);
    }
  }
  async function saveResult() {
    if (!result || saving) return;
    setSaving(true);
    setError("");
    try {
      const { saved, ...item } = result;
      const record = await invoke<SavedTranslation>("save_history", {
        item,
        revision: saved?.revision ?? null,
      });
      setResult((current) =>
        current?.id === record.id ? { ...current, saved: record } : current,
      );
    } catch (e) {
      setError(String(e));
    } finally {
      setSaving(false);
    }
  }
  function openRecord(record: SavedTranslation) {
    if (
      result?.id === record.id &&
      result.saved?.revision === record.revision
    ) {
      setSource(result.source);
      setDirection(result.direction);
      setView("translation");
      return;
    }
    if (
      result &&
      (result.corrected ?? null) !== (result.saved?.corrected ?? null)
    )
      setPreviousEdit(result);
    setSource(record.source);
    setDirection(record.direction);
    setResult({
      ...record,
      corrected: record.corrected ?? undefined,
      saved: record,
    });
    setError("");
    setView("translation");
  }
  function removed(record: SavedTranslation) {
    if (result?.id === record.id) {
      setResult(null);
      if (source === record.source) setSource("");
    }
    setPreviousEdit((previous) =>
      previous?.id === record.id ? null : previous,
    );
    setError("");
  }
  async function toggleRest() {
    setChanging(true);
    setApiError("");
    setShowKey(false);
    setShowLibraryKey(false);
    try {
      await updateConnection("rest", "set_rest", { enabled: !access });
    } catch (e) {
      setApiError(String(e));
    } finally {
      setChanging(false);
    }
  }
  async function toggleMcp(reconnect = false) {
    setChanging(true);
    setShowMcpConfig(false);
    setApiError("");
    try {
      await updateConnection("mcp", "set_mcp", { enabled: !mcp, reconnect });
    } catch (e) {
      // The server may have revoked the meeting before a disconnect failed.
      await updateConnection("mcp", "mcp_status").catch(() => setMcp(null));
      setApiError(String(e));
    } finally {
      setChanging(false);
    }
  }
  async function changeLibraryShare(connection: LibraryConnection, selection: AgentSelection | null) {
    setChanging(true);
    setShowLibraryKey(false);
    setApiError("");
    try {
      await updateConnection(connection, connection === "rest" ? "set_library_rest_share" : "set_library_mcp_share", { selection });
    } finally {
      setChanging(false);
    }
  }
  function refreshConnections() {
    void updateConnection("rest", "rest_status").catch((e) => setApiError(String(e)));
    void updateConnection("mcp", "mcp_status").catch((e) => setApiError(String(e)));
  }
  const sharingMarks = !!(shared?.view?.bookmarks || mcp?.shared_library?.view?.bookmarks);
  useEffect(() => {
    if (!sharingMarks) return;
    window.addEventListener("malimana-bookmarks-changed", refreshConnections);
    return () => window.removeEventListener("malimana-bookmarks-changed", refreshConnections);
  }, [sharingMarks]);
  function showSettings(show: boolean, destination?: SettingsSection) {
    setShowKey(false);
    setShowLibraryKey(false);
    setShowMcpConfig(false);
    if (show) {
      settingsOpener.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
      settingsDestination.current = destination;
      setSettingsSection(destination ?? "settings-models");
      refreshConnections();
    }
    setSettings(show);
  }
  function openSettingsSection(id: SettingsSection) {
    settingsDestination.current = id;
    if (settingsSection === id) focusSettingsSection(id);
    else setSettingsSection(id);
  }
  function toggleSetup(show: boolean) {
    workspaceTitleToFocus.current = show ? "setup-title" : "open-caption-setup";
    setShowSetup(show);
  }
  function openModelGuide() {
    if (liveBusy) return;
    if (settings) showSettings(false);
    workspaceTitleToFocus.current = "model-guide-title";
    setView("model-guide");
    if (workspaceScroll.current) workspaceScroll.current.scrollTop = 0;
  }
  function onLibrarySaved() {
    setLibraryGeneration(generation => generation + 1);
    refreshConnections();
  }
  function showLibrary() {
    if (view !== "library") setLibraryFromLive(liveBusy);
    setLibraryOpened(true);
    setView("library");
    refreshConnections();
  }
  function openSavedLibrary(number: number | null, destination?: LibraryDestination) {
    setLibraryRequest({ number, destination });
    showLibrary();
  }
  function openLiveWorkspace() {
    if (view === "live" && !liveHistoryOpen) return;
    workspaceTitleToFocus.current = "live-workspace-title";
    setLiveHistoryOpen(false);
    setLiveOpened(true);
    setView("live");
  }
  const showLiveStatus = view === "library" && !settings && libraryFromLive;
  const mcpConfig = mcp && JSON.stringify({
    mcpServers: { malimana: {
      command: mcp.executable,
      ...(mcp.link ? { args: ["--mcp-link", mcp.link] }
        : { args: ["--mcp", mcp.socket], env: { MALIMANA_MCP_KEY: mcp.key } }),
    } },
  }, null, 2);
  const codexCommand = mcp?.link ? codexRegistration(mcp.executable, mcp.link) : null;
  async function copy(text: string, which: string) {
    try {
      await navigator.clipboard.writeText(text);
      setCopied(which);
      if (timer.current) clearTimeout(timer.current);
      timer.current = setTimeout(() => setCopied(""), 1800);
    } catch {
      const message = "복사할 텍스트를 선택하고 ⌘C를 눌러 주세요.";
      if (which === "key" || which === "library-key")
        setApiError("키 표시를 누른 뒤 직접 선택해 복사할 수 있습니다.");
      else if (which === "library-url")
        setApiError(message);
      else if (which === "mcp-config" || which === "codex-command") {
        setShowMcpConfig(true);
        setApiError(message);
      }
      else setError(message);
    }
  }
  return (
    <>
      <header className="app-chrome">
        <div className="brand">
          <img className="brand-symbol" src="/brand/symbol.svg" width="44" height="33" alt="" />
          Malimana
        </div>
        <nav className="toolbar work-tabs" aria-label="작업">
          {workTabs.map((tab) => (
            <button key={tab.view} className="work-tab" data-view={tab.view}
              aria-pressed={!settings && (view === tab.view || (historyOpen && tab.view === "translation"))}
              disabled={pending || saving || switching || (liveBusy && tab.view !== "live" && tab.view !== "library")}
              onClick={() => {
                settingsOpener.current = null;
                showSettings(false);
                if (tab.view === "library") showLibrary();
                else if (tab.view === "live" && (liveBusy || (view === "library" && libraryFromLive))) openLiveWorkspace();
                else {
                  if (tab.view === "live") setLiveOpened(true);
                  setView(tab.view);
                }
              }}
            ><NavIcon path={tab.icon} />{tab.title}</button>
          ))}
        </nav>
        <div className="app-settings">
          {access && <span className="rest-status">REST 켜짐</span>}
          <button
            className="api"
            aria-expanded={settings}
            aria-controls="app-settings-panel"
            disabled={liveBusy}
            onClick={() => showSettings(!settings)}
          >
            <NavIcon path="M4 6h16M4 12h16M4 18h16M8 4v4m8 2v4m-6 2v4" />
            설정
          </button>
        </div>
      </header>
      <main className={showLiveStatus ? "with-live-status" : undefined}>
        <Recovery visible={!liveBusy && !settings && view !== "library"} onOpen={openSavedLibrary} onSaved={onLibrarySaved} />
        {showLiveStatus && <div className="library-live-status">
          <span role="status">{liveActivity
            ? <><strong>실시간 자막</strong> · {liveActivity.source === "both" ? "마이크 + 시스템 소리" : inputLabel[liveActivity.source]} · {livePhaseLabel[liveActivity.phase]}{audioStatus && ` · ${audioStatus}`}</>
            : "실시간 자막 세션이 끝났습니다."}</span>
          <button type="button" className="minor" onClick={openLiveWorkspace}>실시간 자막으로 돌아가기</button>
        </div>}
        {settings && (
          <div className="settings-workspace">
            <section id="app-settings-panel" className="settings" aria-label="설정">
              <h1 ref={settingsTitle} tabIndex={-1}>설정</h1>
              <nav className="settings-index" aria-label="설정 항목">
                {settingsSections.map(({ id, title }) => (
                  <button key={id} className="minor" aria-controls={id} aria-pressed={settingsSection === id}
                    onClick={() => openSettingsSection(id)}>{title}</button>
                ))}
              </nav>
              {settingsSection === "settings-version" && <section id="settings-version" className="settings-group" tabIndex={-1}>
                <VersionPanel />
                {themeButton}
                {protection}
                <ProcessingPrivacy settings={openai}/>
              </section>}
              <section id="settings-models" className="settings-group" hidden={settingsSection !== "settings-models"} tabIndex={-1} aria-label="번역 모델">
                {openaiError && <p className="error" role="alert">{openaiError}</p>}
                <div className="model-settings">
                  <h2>로컬 번역 모델 선택</h2>
                  {models && !availableModels.length && (
                    <p>모델 안내에서 Qwen을 설치한 뒤 이 화면에서 선택해 주세요. 직접 준비한 GGUF 모델도 선택할 수 있습니다.</p>
                  )}
                  {models?.runtime_available && <button className="minor" onClick={openModelGuide} disabled={liveBusy}>번역 모델 설치</button>}
                  {models && !models.runtime_available && (
                    <p>로컬 번역 실행기가 없습니다. 앱을 다시 설치하거나 개발 환경에서 <code>sh scripts/prepare-mac.sh 4B</code>로 실행기와 모델을 준비해 주세요.</p>
                  )}
                  <div className="model-setting-row">
                    <label>
                      앱 공통 번역 모델
                      <select
                        aria-label="앱 공통 번역 모델"
                        value={selectedModel ?? ""}
                        disabled={pending || switching || liveBusy}
                        onChange={(e) => void selectModel("common", e.target.value)}
                      >
                        {(!selectedModel || missingModel) && (
                          <option disabled value={selectedModel ?? ""}>
                            {missingModel ? "선택 모델 없음 · 다시 선택" : "모델 선택"}
                          </option>
                        )}
                        {modelOptions}
                      </select>
                    </label>
                    <p>드래그·REST 번역과 Cohere 또는 OpenAI 음성 인식 후의 로컬 자막 번역에 사용합니다.</p>
                  </div>
                  <div className="model-setting-row">
                    <label>
                      번역 탭 모델
                      <select
                        aria-label="번역 탭 모델"
                        value={selectedTextModel ?? ""}
                        disabled={pending || switching || liveBusy}
                        onChange={(e) => void selectModel("text", e.target.value)}
                      >
                        <option value="">앱 공통 모델 사용</option>
                        {selectedTextModel && missingTextModel && (
                          <option disabled value={selectedTextModel}>선택 모델 없음 · 다시 선택</option>
                        )}
                        {modelOptions}
                      </select>
                    </label>
                    <p>번역 탭에서 입력한 한국어·영어 텍스트에 적용됩니다.</p>
                  </div>
                  {modelError && <p className="error" role="alert">{modelError}</p>}
                </div>
                <details className="model-measurements settings-model-routes">
                  <summary>기능별 번역 모델 확인</summary>
                  <TranslationModels routes={routes} />
                </details>
                <OpenAiSettings onChange={preferences => { setOpenAi(preferences); setOpenAiError(""); }} onPending={setOpenAiPending}
                  disabled={pending || liveBusy || !openai} />
              </section>
              <section id="settings-selection" className="settings-group" hidden={settingsSection !== "settings-selection"} tabIndex={-1} aria-labelledby="settings-selection-title">
                <h2 id="settings-selection-title">드래그 번역</h2>
                <SelectionTranslationSettings openai={openai?.selection_translation}
                  localModelStatus={openai ? commonModelStatus : "checking"}
                  onOpenModels={() => openSettingsSection("settings-models")} />
              </section>
              <section id="settings-connections" className="settings-group" hidden={settingsSection !== "settings-connections"} tabIndex={-1} aria-labelledby="settings-connections-title">
                <h2 id="settings-connections-title">에이전트 연결</h2>
                <div className="settings-connection">
                  <div className="settingsHead">
                    <div>
                      <h3>로컬 REST API</h3>
                      <p>보관함에서 승인한 자막을 조회합니다. 공유할 때마다 새 조회 주소와 키를 사용하세요.</p>
                      {openai?.rest_translation && <p>REST 번역 요청은 OpenAI로 전송됩니다.</p>}
                    </div>
                    <button
                      className="minor"
                      disabled={changing}
                      onClick={toggleRest}
                    >
                      {access ? "API 끄기" : "API 켜기"}
                    </button>
                  </div>
                  {access && (
                    <div className="credentials">
                      <label>
                        번역 요청 주소 <code>{access.url}/v1/translate</code>
                      </label>
                      <label>
                        번역 인증 키{" "}
                        <code>{showKey ? access.key : "••••••••••••"}</code>
                      </label>
                      <div>
                        <button onClick={() => setShowKey(!showKey)}>
                          {showKey ? "키 숨기기" : "키 표시"}
                        </button>
                        <button onClick={() => copy(access.key, "key")}>
                          {copied === "key" ? "복사됨" : "키 복사"}
                        </button>
                      </div>
                    </div>
                  )}
                  {shared && (
                    <div className="credentials" aria-label="보관함 REST 조회">
                      <p>공유 중 · {libraryNumber(shared.number)} {shared.title} · 버전 {shared.revision} · {sharedScopeLabel(shared)}</p>
                      <label>
                        자막 조회 주소 <code>{shared.url}</code>
                      </label>
                      <label>
                        자막 조회 키{" "}
                        <code>{showLibraryKey ? shared.key : "••••••••••••"}</code>
                      </label>
                      <div>
                        <button onClick={() => copy(shared.url, "library-url")}>
                          {copied === "library-url" ? "복사됨" : "자막 조회 주소 복사"}
                        </button>
                        <button onClick={() => setShowLibraryKey(!showLibraryKey)}>
                          {showLibraryKey ? "자막 조회 키 숨기기" : "자막 조회 키 표시"}
                        </button>
                        <button onClick={() => copy(shared.key, "library-key")}>
                          {copied === "library-key" ? "복사됨" : "자막 조회 키 복사"}
                        </button>
                        <button disabled={changing} onClick={() => {
                          void changeLibraryShare("rest", null).catch((e) => setApiError(String(e)));
                        }}>공유 해제</button>
                      </div>
                    </div>
                  )}
                </div>
                <div className="settings-connection">
                  <div className="settingsHead">
                    <div>
                      <h3>로컬 MCP</h3>
                      <p role="status">{connectionLabel(mcp)}</p>
                      {mcp && <button className="minor" disabled={changing} onClick={()=>{
                        setApiError("");
                        void refreshMcp().catch(e=>setApiError(String(e)));
                      }}>상태 확인</button>}
                      <p>공유한 기록에서 문서 작성을 요청하면 Codex 초안을 받아 검수하고 직접 저장할 수 있습니다.</p>
                    </div>
                    <button className="minor" disabled={changing} onClick={() => toggleMcp()}>
                      {mcp ? mcp.link ? "재연결 해제" : "MCP 끄기" : "MCP 켜기"}
                    </button>
                  </div>
                  {!mcp && <div className="credentials">
                    <p>‘MCP 켜기’는 이번 실행에만 적용됩니다. 재연결을 켜면 앱을 다시 열 때 MCP가 켜지고, 회의는 매번 따로 승인합니다.</p>
                    <div><button disabled={changing} onClick={() => toggleMcp(true)}>Codex 재연결 켜기</button></div>
                  </div>}
                  {mcp && mcpConfig && (
                    <div className="credentials" aria-label="로컬 MCP 연결">
                      {codexCommand && <>
                        <strong>이 Mac에서 자동 재연결 켜짐</strong>
                        <p>응용 프로그램에 설치한 뒤 등록 명령을 터미널에서 한 번 실행하세요. 이미 등록했다면 다시 실행할 필요가 없습니다.</p>
                        <div><button onClick={() => copy(codexCommand, "codex-command")}>
                          {copied === "codex-command" ? "복사됨" : "Codex 등록 명령 복사"}
                        </button></div>
                        <p>재연결을 해제하면 기존 등록은 무효가 됩니다. 다시 켤 때 새로 등록하세요.</p>
                      </>}
                      <p>{mcp.shared_library
                        ? `공유 중 · ${libraryNumber(mcp.shared_library.number)} ${mcp.shared_library.title} · 버전 ${mcp.shared_library.revision} · ${sharedScopeLabel(mcp.shared_library)}`
                        : "보관함에서 에이전트에게 공유할 자막 기록을 선택하세요."}</p>
                      <div>
                        <button onClick={() => copy(mcpConfig, "mcp-config")}>
                          {copied === "mcp-config" ? "복사됨" : "MCP 연결 설정 복사"}
                        </button>
                        <button onClick={() => setShowMcpConfig(!showMcpConfig)}>
                          {showMcpConfig ? "MCP 연결 설정 숨기기" : "MCP 연결 설정 보기"}
                        </button>
                        {mcp.shared_library && <button disabled={changing} onClick={() => {
                          void changeLibraryShare("mcp", null).catch((e) => setApiError(String(e)));
                        }}>MCP 조회 허용 해제</button>}
                      </div>
                      {showMcpConfig && codexCommand && <textarea className="mcp-config" aria-label="Codex 등록 명령" value={codexCommand} readOnly rows={3} />}
                      {showMcpConfig && <textarea className="mcp-config" aria-label="MCP 연결 설정" value={mcpConfig} readOnly rows={8} />}
                    </div>
                  )}
                </div>
                {apiError && <p role="alert">{apiError}</p>}
              </section>
            </section>
          </div>
        )}
        {libraryOpened && <div className="workspace-content" ref={libraryScroll} hidden={settings || view !== "library"}>
          <LibraryPanel meetings={meetings} liveBusy={liveBusy} active={view === "library" && !settings} generation={libraryGeneration}
            openRequest={libraryRequest} scrollContainer={libraryScroll}
            glossaries={glossaries} onGlossariesChange={setGlossaries}
            restEnabled={!!access} mcpEnabled={!!mcp} sharing={changing}
            restShared={shared} mcpShared={mcp?.shared_library} refreshMcp={refreshMcp}
            onShare={changeLibraryShare} onChange={refreshConnections}
            onRestored={number => setRemovedLibraryNumbers(current => {
              const next = new Set(current);
              next.delete(number);
              return next;
            })}
            onRemoved={number => setRemovedLibraryNumbers(current => new Set(current).add(number))}
            onOpenSettings={liveBusy ? undefined : () => showSettings(true, "settings-connections")}
            onOpenLive={openLiveWorkspace} />
        </div>}
        <div className="workspace-content" ref={workspaceScroll} hidden={settings || view === "library"}>
          {liveOpened && <div className="live-view" hidden={view !== "live"}>
            {openai
              ? <CodexConnection.Provider value={{status:mcp, changing, settings:()=>showSettings(true,"settings-connections"),refresh:refreshMcp,approve:approveDraft}}>
                <LiveSubtitles themeButton={themeButton} meetings={meetings} active={view === "live" && !settings} phase={liveActivity?.phase ?? "idle"} onActivityChange={setLiveActivity} onAudioStatus={setAudioStatus} onLibrarySaved={onLibrarySaved} processingReady={processingReady}
                onOpenLibrary={openSavedLibrary}
                historyOpen={liveHistoryOpen} onHistoryOpen={setLiveHistoryOpen}
                removedLibraryNumbers={removedLibraryNumbers}
                glossaries={glossaries} onGlossariesChange={setGlossaries}
                liveTranslationModel={routes.live}
                localModelStatus={commonModelStatus}
                whisperTranslator={whisperTranslator} onWhisperTranslatorChange={setWhisperTranslator} caption2bStatus={caption2bStatus} caption4bStatus={caption4bStatus}
                installedModel={translationInstalled ? undefined : installedModel}
                onOpenModels={openModelGuide}
                onOpenModelSettings={() => showSettings(true, "settings-models")}
                openaiTranscription={openai.live_transcription}
                openaiTranslation={openai.live_translation} />
                </CodexConnection.Provider>
              : <section className="live-workspace" aria-label="실시간 자막">
                <div className="heading"><h1 id="live-workspace-title" tabIndex={-1}>실시간 자막</h1></div>
                <SetupNotice message={openaiError ? "실시간 처리 설정을 확인하지 못했습니다." : "실시간 처리 설정을 확인하는 중입니다."}>
                  {openaiError && <button className="minor" onClick={() => showSettings(true, "settings-models")}>번역 설정 열기</button>}
                </SetupNotice>
              </section>}
          </div>}
          {view === "live" || view === "library" ? null : view === "model-guide" ? (
            <ModelGuide routes={routes} onOpenSettings={() => showSettings(true, "settings-models")} installer={modelInstaller} />
          ) : view === "home" && showSetup ? (
            <CaptionSetup installer={modelInstaller} onDismiss={() => toggleSetup(false)}
              cloud={openai ? openai.live_transcription || openai.live_translation : null}
              onLive={openLiveWorkspace} onModels={openModelGuide} />
          ) : view === "home" ? (
            <HomePanel onSetup={() => toggleSetup(true)} onLive={openLiveWorkspace}
              onTranslate={() => setView("translation")} onLibrary={() => openSavedLibrary(null)}
              onRecord={openSavedLibrary} onConnections={() => showSettings(true, "settings-connections")}
              textModel={routes.text} onModels={() => showSettings(true, "settings-models")} />
          ) : historyOpen ? (
            <HistoryPanel onOpen={openRecord} onDelete={removed} />
          ) : (
            <section className="translation-workspace" aria-label="번역">
              <div className="heading translation-heading-bar">
                <h1>번역</h1>
                <div className="translation-page-actions">
                  <button className="minor" disabled={pending || saving || switching}
                    onClick={() => { setView("history"); setError(""); }}>번역 기록</button>
                </div>
              </div>
              {textSetupNotice && <SetupNotice id="text-setup-notice" message={textSetupNotice}>
                {(openaiError || (processingReady && textModelStatus !== "checking")) &&
                  <button className="minor" disabled={liveBusy} onClick={() => showSettings(true, "settings-models")}>번역 모델 설정</button>}
              </SetupNotice>}
              <div className="translation-editor">
                <div className="translation-toolbar">
                  <div className="pair" role="group" aria-label="번역 방향">
                    <span>{ko ? "한국어" : "영어"}</span>
                    <button className="swap" onClick={switchLanguage}
                      disabled={pending || saving} aria-label="번역 방향 바꾸기">⇄</button>
                    <span>{ko ? "영어" : "한국어"}</span>
                  </div>
                  <span className="model current-model" title={routes.text}>{routes.text}</span>
                </div>
                {openai?.text_translation && <p id="translation-data-note" className="cloud-data-note">
                  번역할 때 입력한 텍스트를 OpenAI로 전송합니다.
                </p>}
                {error && <p className="translation-error error" role="alert">{error}</p>}
                <div className="translation-panes">
                  <section className="pane input">
                    <div className="translation-pane-head"><label htmlFor="source">원문</label></div>
                    <textarea
                      id="source"
                      lang={ko ? "ko" : "en"}
                      aria-describedby={openai?.text_translation ? "translation-data-note" : undefined}
                      placeholder="번역할 문장을 입력하세요."
                      value={source}
                      disabled={pending}
                      onChange={(e) => {
                        setSource(e.target.value);
                        setError("");
                      }}
                      onKeyDown={(e) => {
                        if (
                          (e.metaKey || e.ctrlKey) &&
                          e.key === "Enter" &&
                          !e.nativeEvent.isComposing
                        ) {
                          e.preventDefault();
                          void translate();
                        }
                      }}
                    />
                    <div className="translation-pane-foot model">
                      <span id="text-count-limit" className={count > 2000 ? "warn" : ""}>
                        {count.toLocaleString()} / 2,000
                        {count > 2000 && "자까지 입력할 수 있습니다."}
                      </span>
                      <button className="primary"
                        disabled={!canTranslate}
                        aria-describedby={textSetupNotice ? "text-setup-notice" : count > 2000 ? "text-count-limit" : undefined}
                        onClick={translate}>
                        번역하기 <kbd aria-hidden="true">⌘↩</kbd>
                      </button>
                    </div>
                  </section>
                  <section className="pane output">
                    <div className="translation-pane-head">
                      <h2 className="translation-heading">
                        {result && result.source !== source
                          ? "이전 입력의 번역 결과"
                          : "번역 결과"}
                        {pending && <TranslationSpinner />}
                      </h2>
                    </div>
                    {result ? (
                      <textarea
                        className="translated"
                        aria-label="번역 결과 편집"
                        value={result.corrected ?? result.translation}
                        disabled={pending}
                        lang={result.direction === "ko-en" ? "en" : "ko"}
                        onChange={(e) =>
                          setResult({
                            ...result,
                            corrected:
                              e.target.value === result.translation
                                ? undefined
                                : e.target.value,
                          })
                        }
                      />
                    ) : (
                      <div className="translated empty" aria-live="polite">
                        <img className="translation-mari" src={pending ? "/brand/mascot/translating.png" : "/brand/mascot/idle.png"} width="76" height="76" alt="" />
                        {!pending && <span>번역 결과가 여기에 표시됩니다.</span>}
                      </div>
                    )}
                    <div className="translation-pane-foot translation-result-actions">
                      {result && <button className="minor" onClick={() => copy(result.corrected ?? result.translation, "result")}>
                        {copied === "result" ? "복사됨" : "결과 복사"}
                      </button>}
                      {result?.corrected !== undefined && (
                        <button
                          className="minor"
                          disabled={pending}
                          onClick={() =>
                            setResult({ ...result, corrected: undefined })
                          }
                        >
                          초안 복원
                        </button>
                      )}
                      {result && (
                        <button
                          className="minor"
                          disabled={
                            saving ||
                            pending ||
                            (!!result.saved &&
                              result.saved.corrected === (result.corrected ?? null))
                          }
                          onClick={saveResult}
                        >
                          {saving
                            ? "저장 중…"
                            : !result.saved
                              ? "기록 저장"
                              : result.saved.corrected ===
                                  (result.corrected ?? null)
                                ? "저장됨"
                                : "변경 저장"}
                        </button>
                      )}
                    </div>
                  </section>
                </div>
                {result && <div className="translation-result-info model">
                  <span>실행 모델 {result.model.replace(/\.gguf$/i, "")}</span>
                  <span>소요 시간 {(result.elapsed_ms / 1000).toFixed(1)}초</span>
                </div>}
              </div>
              {result?.saved && (
                <details className="previous metadata">
                  <summary>저장한 번역 정보</summary>
                  <dl>
                    <dt>저장 시각</dt>
                    <dd>
                      {new Date(result.saved.created_at).toLocaleString("ko-KR")}
                    </dd>
                    <dt>마지막 수정</dt>
                    <dd>
                      {new Date(result.saved.updated_at).toLocaleString("ko-KR")}
                    </dd>
                    <dt>모델</dt>
                    <dd>{result.model}</dd>
                    {result.model_sha256 && <><dt>모델 SHA-256</dt>
                      <dd>{result.model_sha256}</dd></>}
                    <dt>프롬프트 템플릿 SHA-256</dt>
                    <dd>{result.prompt_sha256}</dd>
                    <dt>런타임</dt>
                    <dd>{result.runtime_version}</dd>
                    <dt>AI 초안</dt>
                    <dd>{result.translation}</dd>
                  </dl>
                </details>
              )}
              {previousEdit && (
                <details className="previous">
                  <summary>직전 교정본</summary>
                  <p>{previousEdit.corrected ?? previousEdit.translation}</p>
                  <button
                    className="minor"
                    onClick={() =>
                      copy(
                        previousEdit.corrected ?? previousEdit.translation,
                        "previous",
                      )
                    }
                  >
                    {copied === "previous" ? "복사됨" : "교정본 복사"}
                  </button>
                </details>
              )}
            </section>
          )}
        </div>
      </main>
    </>
  );
}
createRoot(document.getElementById("root")!).render(<App />);
