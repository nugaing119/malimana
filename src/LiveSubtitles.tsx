import { useAudioRecording, type AudioEvent } from "./AudioRecording";
import { BookmarkContext, translationArrived, useBookmarks } from "./Bookmarks";
import { MeetingResult, type SkipNotices } from "./MeetingResult";
import type { LibraryDestination } from "./library";
import { CaptionTerms } from "./CaptionTerms";
import { MeetingOptions, JobStatus, type Meetings } from "./MeetingTools";
import { captionWindow, emptyCaptions, updateCaptions, useDraftRank, type CaptionEvent } from "./live-caption-window";
import { Channel, invoke } from "@tauri-apps/api/core";
import { memo, useEffect, useMemo, useReducer, useRef, useState } from "react";
import { InputLevels, emptyLevels } from "./InputLevels";
import { LiveGlossaryControls, persistGlossaries, type GlossarySettings } from "./LiveGlossary";
import { liveAsrModels } from "./asr-models";
import { PrivacySettingsButton, SetupNotice, type LocalModelStatus } from "./SetupNotice";
import { hasCaptionPanel, useCaptionOverlay, type CaptionPhase } from "./useCaptionOverlay";
import type { CaptionModelId } from "./useModelInstall";
import { whisperTranslatorLabel, type WhisperTranslator } from "./whisper-translation";
import {
  captionTimestamp, isBilingual, type SaveReceipt, CaptionList, LiveCopyCaptions, LiveCaptionHistory, SaveLiveCaptions, directionLabels, sourceLabel, liveEngineLabel,
  type AudioInput, type LiveDirection, type LiveEngine, type Row, type Source,
} from "./LiveCaptionHistory";
type Event =
  | AudioEvent
  | { kind: "preparing" | "capturing" | "finishing" | "skipped" | "stopped" }
  | { kind: "paused"; automatic?: boolean; message?: string }
  | { kind: "input_level"; input: AudioInput; level: number }
  | { kind: "engine_selected"; engine: LiveEngine }
  | { kind: "session_started"; id: string }
  | { kind: "library_saved"; receipt: SaveReceipt }
  | { kind: "library_save_failed"; message: string }
  | { kind: "permission_required"; input: AudioInput }
  | CaptionEvent
  | { kind: "failed"; message: string };
type Run = { glossaryName?: string; stopAt?: number; startedAt?: number; controlVersion: number; finishing?: boolean; token?: number; engine: LiveEngine | null; stopRequested: boolean; pausePending?: boolean; permissionDenied?: boolean; discarded: Partial<Record<AudioInput, number>> };
// Keep the reader's scroll state mounted, but skip drawing incoming rows behind the library.
const LiveCaptionList = memo(CaptionList, (previous, next) =>
  previous.liveSession?.visible === false && next.liveSession?.visible === false);
export type LiveSetupStatus = {
  whisperHintBytes: number;
  device: { chip: string | null; memoryGb: number | null; osVersion: string | null };
  recommendedEngine: "whisper_turbo_fp16" | "whisper_turbo_q5";
  automaticEngine: "whisper_turbo_fp16" | "whisper_turbo_q5" | "whisper_small";
  supported: boolean;
  microphoneBlocked: boolean;
  whisperRuntime: boolean;
  whisperSmall: boolean;
  whisperMedium: boolean;
  whisperTurboFp16: boolean;
  whisperTurboQ5: boolean;
  cohereTranscribe2: boolean;
};
export type AppleStatus = "ready" | "engine_missing" | "engine_outdated" | "unsupported_os" | "model_missing" | "translation_missing" | "translation_unavailable" | "unavailable";
type AppleAvailability = { direction: LiveDirection; status: AppleStatus };
export type LiveActivity = { phase: Exclude<CaptionPhase, "idle">; source: Source };
export const livePhaseLabel: Record<LiveActivity["phase"], string> = {
  preparing: "실시간 자막과 오디오 입력을 준비하는 중…",
  capturing: "듣는 중",
  pausing: "마지막 발화를 저장하는 중…",
  paused: "일시정지됨",
  resuming: "오디오 입력을 다시 여는 중…",
  stopping: "마지막 자막을 처리하고 저장하는 중…",
};
type LiveCaptionOptions = { glossaryHints: boolean; source: Source; direction: LiveDirection; engine: LiveEngine | null };
const optionsStorageKey = "malimana.live-caption-options";
const defaultOptions: LiveCaptionOptions = { glossaryHints: true, source: "system", direction: "ko-ko", engine: null };

function isOption<Key extends string>(value: unknown, labels: Record<Key, string>): value is Key {
  return typeof value === "string" && Object.hasOwn(labels, value);
}

function loadOptions(): LiveCaptionOptions {
  try {
    const saved = JSON.parse(localStorage.getItem(optionsStorageKey) ?? "null");
    return {
      glossaryHints: saved?.glossaryHints !== false,
      source: isOption(saved?.source, sourceLabel) ? saved.source : defaultOptions.source,
      direction: isOption(saved?.direction, directionLabels) ? saved.direction : defaultOptions.direction,
      engine: isOption(saved?.engine, liveEngineLabel) ? saved.engine : defaultOptions.engine,
    };
  } catch {
    return defaultOptions;
  }
}

const appleStatusLabel: Record<Exclude<AppleStatus, "ready">, string> = {
  engine_missing: "이 빌드에는 Apple SpeechTranscriber가 포함되어 있지 않습니다.",
  engine_outdated: "이 언어를 사용하려면 Apple SpeechTranscriber 실행기를 업데이트해 주세요.",
  unsupported_os: "Apple SpeechTranscriber는 macOS 26 이상에서 사용할 수 있습니다.",
  model_missing: "선택한 입력 언어의 Apple 음성 인식 모델이 없습니다. 다른 입력 언어나 Whisper를 선택해 주세요.",
  translation_missing: "시스템 설정 → 일반 → 언어 및 지역 → 번역 언어에서 한국어와 영어를 다운로드해 주세요.",
  translation_unavailable: "이 Mac에서 Apple 한영 번역을 준비하지 못했습니다.",
  unavailable: "이 Mac에서 Apple SpeechTranscriber를 준비하지 못했습니다.",
};

function Elapsed({ start }: {start: number}) {
  const [now,setNow] = useState(Date.now);
  useEffect(() => {
    const clock = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(clock);
  }, []);
  return <>경과 {captionTimestamp(Math.max(0, now-start))}</>;
}

export function LiveSubtitles({
  themeButton,
  meetings,
  active: visible = true, phase, onActivityChange, onAudioStatus, onLibrarySaved, onOpenLibrary, removedLibraryNumbers,
  processingReady, glossaries, onGlossariesChange, liveTranslationModel, localModelStatus, onOpenModels,
  whisperTranslator, onWhisperTranslatorChange, caption2bStatus, caption4bStatus,
  onOpenModelSettings, historyOpen, onHistoryOpen, installedModel,
  openaiTranscription = false, openaiTranslation = false,
}: {
  themeButton: React.ReactNode;
  meetings: Meetings;
  active?: boolean;
  phase: CaptionPhase;
  onActivityChange: (activity: LiveActivity | null) => void;
  onAudioStatus: (status: string) => void;
  onLibrarySaved: () => void;
  onOpenLibrary: (number: number, destination?: LibraryDestination) => void;
  removedLibraryNumbers: ReadonlySet<number>;
  processingReady: boolean;
  glossaries: GlossarySettings;
  onGlossariesChange: (settings: GlossarySettings) => void;
  liveTranslationModel: string;
  localModelStatus: LocalModelStatus;
  caption2bStatus: LocalModelStatus;
  caption4bStatus: LocalModelStatus;
  whisperTranslator: WhisperTranslator;
  onWhisperTranslatorChange: (value: WhisperTranslator) => void;
  onOpenModels: () => void;
  onOpenModelSettings: () => void;
  historyOpen: boolean;
  onHistoryOpen: (open: boolean) => void;
  installedModel?: CaptionModelId;
  openaiTranscription?: boolean;
  openaiTranslation?: boolean;
}) {
  const [nextGlossary, setNextGlossary] = useState<string | null>(null);
  const [bindingError, setBindingError] = useState("");
  const [options, setOptions] = useState(loadOptions);
  const { source, direction, engine } = options;
  const [setup, setSetup] = useState<LiveSetupStatus | null>(null);
  const [setupFailed, setSetupFailed] = useState(false);
  const [setupAttempt, setSetupAttempt] = useState(0);
  const [microphoneDenied, setMicrophoneDenied] = useState(false);
  const [systemDenied, setSystemDenied] = useState(false);
  const [speechAvailability, setSpeechAvailability] = useState<AppleAvailability | null>(null);
  const [translationAvailability, setTranslationAvailability] = useState<AppleAvailability | null>(null);
  const viewGeneration = useRef(0);
  const [sessionGeneration, setSessionGeneration] = useState(0);
  const [startedAt, setStartedAt] = useState(0);
  const [stoppedAt, setStoppedAt] = useState(0);
  const [latency, setLatency] = useState<number>();
  const [automatic, setAutomatic] = useState<SaveReceipt>();
  const [saveError, setSaveError] = useState("");
  const [savingArchive, setSavingArchive] = useState(false);
  const startButton = useRef<HTMLButtonElement>(null);
  const [sessionId, setSessionId] = useState<string | null>(null);
  const [focus,setFocus]=useState(false);
  const [captions, dispatchCaption] = useReducer(updateCaptions, emptyCaptions);
  const audio = useAudioRecording(phase);
  useEffect(() => { onAudioStatus(audio.status); }, [audio.status, onAudioStatus]);
  const busy = phase !== "idle";
  const marks = useBookmarks(sessionId, !historyOpen && (visible || busy));
  const [foldEchoes, setFoldEchoes] = useState(true);
  const fold = source === "both" && busy && foldEchoes;
  const captionView = useMemo(() => captionWindow(captions,
    fold && marks.ids ? {marks:marks.ids} : undefined), [captions, fold, marks.ids]);
  const overlayRows = useMemo(() => {
    const tail: Row[] = [];
    for (let i = Math.max(0, captionView.count - 24); i < captionView.count; i++) {
      const row = captionView.at(i);
      if (row && row.echoOf === undefined) tail.push(row);
    }
    return tail;
  }, [captionView]);
  const [error, setError] = useState("");
  const micRankFailed = useDraftRank(sessionId, "microphone", captions.drafts.microphone, dispatchCaption);
  const systemRankFailed = useDraftRank(sessionId, "system", captions.drafts.system, dispatchCaption);
  const readerError = error || (micRankFailed || systemRankFailed ? "이전 임시 자막의 위치를 다시 확인하는 중입니다." : "");
  const [skips, setSkips] = useState<SkipNotices>({ count: 0, recent: [] });
  const [automaticPause, setAutomaticPause] = useState(false);
  const active = useRef<Run | null>(null);
  const levels = useRef(emptyLevels());
  const microphoneDenials = useRef(0);
  useEffect(() => { if (!busy) setFocus(false); }, [busy]);
  useEffect(()=>{
    if(!focus||!visible)return;
    const escape=(e:KeyboardEvent)=>{if(e.key==="Escape"&&!document.querySelector("dialog[open]"))setFocus(false)};
    window.addEventListener("keydown",escape);
    return ()=>window.removeEventListener("keydown",escape);
  },[focus,visible]);
  function setPhase(next: CaptionPhase) {
    onActivityChange(next === "idle" ? null : { phase: next, source });
  }
  const crossLanguage = isBilingual(direction);
  const canSelectEngine = !openaiTranscription;
  const turboReady = setup?.whisperTurboFp16;
  const automaticEngine = setupFailed ? undefined : setup?.automaticEngine;
  const automaticLabel = automaticEngine ? liveEngineLabel[automaticEngine] : setupFailed ? "확인 불가" : "확인 중";
  const selectedEngine = canSelectEngine ? engine ?? automaticEngine : "whisper_small";
  const chooseTranslator = canSelectEngine && !openaiTranslation && crossLanguage && (selectedEngine?.startsWith("whisper_") ?? true);
  const appleTextOnly = chooseTranslator && whisperTranslator === "apple";
  const appleStatus = speechAvailability?.direction === direction ? speechAvailability.status : null;
  const appleTextStatus = translationAvailability?.direction === direction ? translationAvailability.status : null;
  const installationNeeded: Record<LiveEngine, boolean> = {
    whisper_small: !!setup && (!setup.whisperRuntime || !setup.whisperSmall),
    whisper_medium: !!setup && (!setup.whisperRuntime || !setup.whisperMedium),
    whisper_turbo_fp16: turboReady === false,
    whisper_turbo_q5: !!setup && !setup.whisperTurboQ5,
    cohere_transcribe_2: setup?.cohereTranscribe2 === false,
    apple_speech: appleStatus === "engine_missing" || appleStatus === "engine_outdated"
      || appleStatus === "model_missing" || appleStatus === "translation_missing",
  };
  const engineInfo = selectedEngine && liveAsrModels[selectedEngine];
  const sessionEngine = active.current?.engine;
  const usesCohere = selectedEngine === "cohere_transcribe_2";
  const canUseGlossary = canSelectEngine && selectedEngine !== "apple_speech";
  const preferred = glossaries.glossaries.find(item => item.id === glossaries.selected);
  const choice = nextGlossary === null ? preferred : glossaries.glossaries.find(item => item.id === nextGlossary);
  useEffect(() => {
    if (nextGlossary && !choice) setNextGlossary(null);
  }, [nextGlossary, choice]);
  const glossaryText = canUseGlossary ? choice?.text ?? null : null;
  // Preserve the user's earlier global preference for existing dictionaries.
  // Technical presets opt into a per-dictionary preference on creation.
  const hintTooLong = useMemo(() => {
    const column = direction.startsWith("ko") ? 0 : 1;
    const terms = (glossaryText ?? "").split("\n").filter(row => row.trim()).map(row => row.split("|")[column]?.trim());
    return !!setup && new TextEncoder().encode(terms.join(", ")).length > setup.whisperHintBytes;
  }, [glossaryText, direction, setup]);
  const glossaryHints = !hintTooLong && (choice?.whisperHints ?? options.glossaryHints);
  function changeHints(enabled: boolean) {
    if (choice?.whisperHints === undefined) {
      updateOptions({ glossaryHints: enabled });
      return;
    }
    const next = { ...glossaries, glossaries: glossaries.glossaries.map(g =>
      g.id === choice.id ? { ...g, whisperHints: enabled } : g
    ) };
    try {
      persistGlossaries(next);
      onGlossariesChange(next);
      setBindingError("");
    } catch {
      setBindingError("이 용어집의 힌트 설정을 저장하지 못했습니다.");
    }
  }
  const cloudTranslation = crossLanguage && openaiTranslation && selectedEngine !== "apple_speech";
  const usesCommonModel = crossLanguage && !cloudTranslation && selectedEngine !== "apple_speech"
    && (!chooseTranslator || whisperTranslator === "common");
  const microphoneBlocked = source !== "system" && (setup?.microphoneBlocked || microphoneDenied);
  const affectedPermission = microphoneBlocked ? "microphone"
    : source !== "microphone" && systemDenied ? "system" : null;
  const permissionMessage = affectedPermission === "microphone"
    ? "마이크를 사용하려면 시스템 설정에서 Malimana를 허용해 주세요."
    : affectedPermission === "system"
      ? "시스템 소리를 캡처하려면 화면 및 시스템 오디오 녹음에서 Malimana를 허용한 뒤 앱을 다시 열어 주세요."
      : null;
  let setupNotice: { message: string; action?: "retry" | "models" | "settings" } | undefined;
  if (!processingReady) setupNotice = { message: "실시간 처리 설정을 확인하는 중입니다." };
  else if (setupFailed) setupNotice = { message: "실시간 자막 준비 상태를 확인하지 못했습니다.", action: "retry" };
  else if (!setup) setupNotice = { message: "오디오 입력과 자막 모델을 확인하는 중입니다." };
  else if (!setup.supported) setupNotice = { message: "이 환경에서는 실시간 자막을 사용할 수 없습니다." };
  else if (canSelectEngine && selectedEngine === "apple_speech") {
    if (!appleStatus) setupNotice = { message: "선택한 언어의 Apple 언어 팩을 확인하는 중입니다." };
    else if (appleStatus !== "ready") setupNotice = { message: appleStatusLabel[appleStatus], action: "models" };
  } else if (canSelectEngine && usesCohere) {
    if (!setup.cohereTranscribe2) setupNotice = { message: "Cohere 실행기, 2B Q8 모델과 음성 감지 모델을 준비해 주세요.", action: "models" };
  } else if (canSelectEngine && !setup.whisperRuntime) {
    setupNotice = { message: "실시간 Whisper 실행기와 음성 감지 모델을 준비해 주세요.", action: "models" };
  } else if (canSelectEngine && selectedEngine && installationNeeded[selectedEngine]) {
    setupNotice = { message: `${liveEngineLabel[selectedEngine]} 모델을 설치해 주세요.`, action: "models" };
  }
  if (!setupNotice && appleTextOnly && appleTextStatus !== "ready") {
    if (!appleTextStatus) setupNotice = { message: "Apple 기기 내 번역을 확인하는 중입니다." };
    else setupNotice = { message: appleTextStatus === "translation_missing"
      ? "시스템 설정 → 일반 → 언어 및 지역에서 한국어·영어 번역 팩을 받거나 자막 옵션에서 Qwen 4B를 선택해 주세요."
      : "이 Mac에서 Apple 번역을 준비할 수 없습니다. macOS 26 이상과 한국어·영어 번역 팩을 확인하거나 자막 옵션에서 Qwen 4B를 선택해 주세요.", action: "retry" };
  }
  const qwenStatus = whisperTranslator === "qwen_2b" ? caption2bStatus
    : whisperTranslator === "qwen_4b" ? caption4bStatus : null;
  if (!setupNotice && chooseTranslator && qwenStatus && qwenStatus !== "ready") {
    const label = whisperTranslatorLabel[whisperTranslator];
    setupNotice = qwenStatus === "checking" ? { message: label + " 설치 상태를 확인하는 중입니다." }
      : { message: qwenStatus === "missing" ? `모델 안내에서 ${label} 모델을 설치해 주세요.`
        : `${label} 모델과 로컬 번역 실행기를 확인해 주세요.`, action: "models" };
  }
  if (!setupNotice && usesCommonModel && localModelStatus !== "ready") {
    setupNotice = localModelStatus === "checking" ? { message: "로컬 번역 모델을 확인하는 중입니다." }
      : localModelStatus === "unavailable" ? { message: "설치된 번역 모델을 읽지 못했습니다.", action: "settings" }
      : localModelStatus === "runtime_missing" ? { message: "한영 자막에 사용할 로컬 번역 실행기를 준비해 주세요.", action: "settings" }
      : { message: "한영 자막에 사용할 로컬 번역 모델을 설정에서 선택해 주세요.", action: "settings" };
  }
  const readyToStart = !audio.picking && !setupNotice && !microphoneBlocked;
  const translationModel = !crossLanguage ? null
    : selectedEngine === "apple_speech" ? whisperTranslatorLabel.apple
    : chooseTranslator && whisperTranslator !== "common" ? whisperTranslatorLabel[whisperTranslator] : liveTranslationModel;
  const dataNotice = openaiTranscription
    ? cloudTranslation
      ? "선택한 입력의 오디오를 실시간 전사와 번역을 위해 OpenAI로 보냅니다."
      : "선택한 입력의 오디오를 실시간 전사를 위해 OpenAI로 보냅니다."
    : cloudTranslation
      ? `확정된 전사문과 최근 번역 문맥${glossaryText ? ", 해당 발화에 일치한 용어 표기" : ""}를 OpenAI로 보냅니다. 번역을 정정할 때는 해당 번역문도 함께 보냅니다.`
      : "";

  function updateOptions(patch: Partial<LiveCaptionOptions>) {
    setOptions((current) => ({ ...current, ...patch }));
  }

  useEffect(() => {
    try {
      localStorage.setItem(optionsStorageKey, JSON.stringify(options));
    } catch {
      // The current session can still use its selections if storage is unavailable.
    }
  }, [options]);

  useEffect(() => () => {
    const run = active.current;
    active.current = null;
    onActivityChange(null);
    if (run?.token !== undefined) {
      void invoke("stop_live_translation", { token: run.token }).catch(() => {});
    }
  }, [onActivityChange]);

  useEffect(() => {
    if (!visible || busy) return;
    let active = true;
    let request = 0;
    const refresh = () => {
      const expected = ++request;
      const confirmedDenials = microphoneDenials.current;
      void invoke<LiveSetupStatus>("live_setup_status").then((status) => {
        if (!active || request !== expected) return;
        setSetup(status);
        setSetupFailed(false);
        if (!status.microphoneBlocked && confirmedDenials === microphoneDenials.current) {
          setMicrophoneDenied(false);
        }
      }).catch(() => {
        if (active && request === expected) setSetupFailed(true);
      });
      if (!canSelectEngine) return;
      const checkApple = async (translationOnly: boolean) => {
        const status = await invoke<AppleStatus>("apple_speech_status", { direction, translationOnly })
          .catch(() => "unavailable" as const);
        if (active && request === expected) {
          const update = translationOnly ? setTranslationAvailability : setSpeechAvailability;
          update({ direction, status });
        }
      };
      void checkApple(false);
      if (appleTextOnly) void checkApple(true);
    };
    refresh();
    window.addEventListener("focus", refresh);
    return () => { active = false; window.removeEventListener("focus", refresh); };
  }, [visible, busy, canSelectEngine, direction, appleTextOnly, setupAttempt, installedModel]);

  function clearSessionView() {
    setBindingError("");
    const generation = ++viewGeneration.current;
    setSessionGeneration(generation);
    setSessionId(null);
    setAutomatic(undefined);
    setSavingArchive(false);
    setSaveError("");
    setStartedAt(0);
    setStoppedAt(0);
    setLatency(undefined);
    dispatchCaption({ kind: "reset" });
    setError("");
    setSkips({ count: 0, recent: [] });
    setAutomaticPause(false);
    levels.current = emptyLevels();
    return generation;
  }

  function prepareNextSession() {
    if (busy || active.current || savingArchive || stoppedAt === 0) return;
    clearSessionView();
    if (startButton.current?.disabled === false) startButton.current.focus();
    else document.getElementById("live-workspace-title")?.focus();
  }

  async function start() {
    if (!readyToStart || active.current) return;
    const run: Run = { controlVersion: 0, engine: canSelectEngine ? engine : null, stopRequested: false, discarded: {} };
    active.current = run;
    audio.begin();
    run.glossaryName = canUseGlossary ? choice?.name : undefined;
    let remember = canUseGlossary ? choice?.id ?? (nextGlossary === "" ? "" : null) : null;
    let liveId: string | undefined;
    const generation = clearSessionView();
    if (source !== "microphone") setSystemDenied(false);
    setPhase("preparing");
    const events = new Channel<Event>();
    events.onmessage = (event) => {
      // A pending file can complete after the user has returned to captions.
      // The native audio slot prevents two recordings from being active at once.
      if (event.kind === "audio_saved" || event.kind === "audio_save_failed" || event.kind === "audio_save_pending") {
        audio.receive(event);
        return;
      }
      if (active.current !== run) return;
      if (event.kind === "input_level") {
        const signal = levels.current[event.input];
        signal.level = event.level;
        if (event.level > 0) {
          const at = performance.now();
          if (at - signal.lastSound >= 10_000) signal.lastCaption = at;
          signal.lastSound = at;
        }
      } else if (event.kind === "engine_selected") {
        run.engine = event.engine;
      } else if (event.kind === "session_started") {
        liveId = event.id;
        setNextGlossary(null);
        setSessionId(event.id);
        run.startedAt = Date.now();
        setStartedAt(run.startedAt);
      } else if (event.kind === "library_saved") {
        setAutomatic(event.receipt);
        setSaveError("");
        onLibrarySaved();
      } else if (event.kind === "library_save_failed") {
        setSaveError(event.message);
      } else if (event.kind === "stopped") {
        audio.finish();
        active.current = null;
        setStoppedAt(run.stopAt ?? Date.now());
        dispatchCaption({ kind: "clear_drafts" });
        setPhase("idle");
      } else if (event.kind === "permission_required") {
        run.permissionDenied = true;
        if (event.input === "microphone") {
          microphoneDenials.current++;
          setMicrophoneDenied(true);
        } else {
          setSystemDenied(true);
        }
      } else if (event.kind === "failed") {
        if (!run.permissionDenied) setError(event.message);
      } else {
        if (event.kind === "capturing" && !run.stopRequested) {
          run.controlVersion++;
          run.finishing = false;
          run.permissionDenied = false;
          if (source !== "system") setMicrophoneDenied(false);
          if (source !== "microphone") setSystemDenied(false);
          setAutomaticPause(false);
          levels.current = emptyLevels();
          setPhase("capturing");
        }
        if (event.kind === "paused" && !run.stopRequested) {
          run.controlVersion++;
          run.finishing = false;
          setAutomaticPause(!!event.automatic && !event.message);
          if (event.message) setError(event.message);
          dispatchCaption({ kind: "clear_drafts" });
          setPhase("paused");
        }
        if (event.kind === "finishing") {
          run.controlVersion++;
          run.finishing = true;
          setPhase("stopping");
        }
        if (event.kind === "skipped" && run.startedAt !== undefined) {
          const elapsed = Math.max(0, Date.now() - run.startedAt);
          setSkips(previous => ({ count:previous.count+1, recent:[...previous.recent.slice(-7),elapsed] }));
        }
        if (event.kind === "original") {
          levels.current[event.input].lastCaption=performance.now();
          if (liveId && remember !== null) {
            const id = liveId;
            void invoke("remember_live_glossary", { id, glossary:remember }).catch(() => {
              if (viewGeneration.current === generation)
                setBindingError("회의 용어집 연결 실패 · 종료 후 보관함에서 다시 선택하세요.");
            });
            remember = null;
          }
        }
        if (event.kind === "translation" || (!crossLanguage && event.kind === "original")) setLatency(event.after_speech_ms);
        if (event.kind === "discarded") {
          const previous = run.discarded[event.input] ?? 0;
          run.discarded[event.input] = Math.max(previous, event.sequence);
        }
        if (event.kind === "preview" && (run.stopRequested || run.finishing || (run.discarded[event.input] ?? 0) >= event.sequence)) return;
        if (event.kind === "preview" || event.kind === "original" || event.kind === "discarded" ||
            event.kind === "translation" || event.kind === "translation_unavailable") {
          dispatchCaption({ kind: "event", event, direction, receivedAt: performance.now() });
          if (event.kind === "translation") translationArrived(event.sequence);
        }
      }
    };
    try {
      const token = await invoke<number>("start_live_translation", {
        audioToken: audio.token,
        saveOnStop: meetings.prefs.saveOnStop,
        source, direction, engine: canSelectEngine ? engine : null,
        whisperTranslator: chooseTranslator ? whisperTranslator : null, glossaryText, glossaryHints, events,
      });
      run.token = token;
      if (active.current !== run || run.stopRequested) {
        await invoke("stop_live_translation", { token });
      }
    } catch (failure) {
      if (active.current !== run) return;
      active.current = null;
      audio.finish();
      setError(String(failure));
      setPhase("idle");
    }
  }

  async function stop() {
    const run = active.current;
    if (!run || run.stopRequested) return;
    run.stopRequested = true;
    run.stopAt = Date.now();
    setPhase("stopping");
    if (run.token !== undefined) {
      try {
        await invoke("stop_live_translation", { token: run.token });
      } catch (failure) {
        if (active.current !== run) return;
        run.stopRequested = false;
        run.stopAt = undefined;
        setError(String(failure));
        setPhase(phase);
      }
    }
  }

  async function pauseOrResume(paused: boolean) {
    const run = active.current;
    if (run?.token === undefined || run.stopRequested || run.pausePending || phase !== (paused ? "capturing" : "paused")) return;
    run.pausePending = true;
    if (!paused) run.permissionDenied = false;
    const version = run.controlVersion;
    setError("");
    setPhase(paused ? "pausing" : "resuming");
    try {
      await invoke("set_live_paused", { token: run.token, paused });
    } catch (failure) {
      if (active.current !== run || run.stopRequested || run.controlVersion !== version) return;
      setPhase(phase);
      setError(String(failure));
    } finally {
      run.pausePending = false;
    }
  }

  const recognizing = Object.values(captions.drafts).some(Boolean);
  const pending = useMemo(() => {
    if (!crossLanguage || phase !== "capturing") return undefined;
    let oldest: typeof captions.recent[number] | undefined;
    for (const row of captions.recent) {
      if (!row.translation && !row.translation_error && (!oldest || row.confirmedAt < oldest.confirmedAt)) oldest = row;
    }
    return oldest;
  }, [crossLanguage, phase, captions.recent]);
  const [late, setLate] = useState(false);
  useEffect(() => {
    if (!pending) { setLate(false); return; }
    const remaining = pending.confirmedAt + 3000 - performance.now();
    setLate(remaining <= 0);
    if (remaining <= 0) return;
    const timeout = setTimeout(() => setLate(true), remaining);
    return () => clearTimeout(timeout);
  }, [pending]);
  let status = phase === "idle" ? "" : livePhaseLabel[phase];
  if (phase === "capturing") {
    status = recognizing ? "인식 중" : "듣는 중";
    if (pending) status = late ? "번역 지연 · 3초 이상" : "번역 중";
  } else if (phase === "paused" && automaticPause) {
    status = "Mac의 덮개 닫힘 또는 잠자기로 자막이 자동으로 일시정지되었습니다.";
  }
  const overlay = useCaptionOverlay(visible && !historyOpen, phase, readerError || (busy ? "" : permissionMessage) || status, direction, sessionGeneration, overlayRows, action => {
    if (action === "bookmark") {
      const sequence = captions.latestConfirmed;
      if (sequence !== undefined) void marks.toggle(sequence);
      return;
    }
    if (action === "stop") void stop();
    else void pauseOrResume(action === "pause");
  });

  if (historyOpen) return <LiveCaptionHistory onDeleted={id => {
    if (id === sessionId) clearSessionView();
  }} onBack={() => onHistoryOpen(false)}
    onLibrarySaved={onLibrarySaved} onOpenLibrary={onOpenLibrary} removedLibraryNumbers={removedLibraryNumbers} />;

  return (
    <section className="live-workspace" data-focus={focus&&visible} aria-label="실시간 자막">
      <div className="heading">
        <h1 id="live-workspace-title" tabIndex={-1}>실시간 자막</h1>
        <div className="live-heading-actions">
          {themeButton}
          <button disabled={!busy && !captionView.count} className="minor live-focus" aria-pressed={focus} onClick={()=>setFocus(!focus)} title="집중 모드에서 Esc로 돌아옵니다">{focus?"집중 해제":"집중 모드"}</button>
          <button className="minor history-link" disabled={busy} onClick={() => onHistoryOpen(true)}>자막 기록</button>
          {hasCaptionPanel && <>
            <button className="minor" aria-pressed={overlay.open} disabled={overlay.shielded || overlay.hiding}
              aria-keyshortcuts="Control+Alt+Meta+C" title="작은 창 표시 또는 숨기기 (⌃⌥⌘C)"
              onClick={event => void overlay.toggle(event.detail === 0)}>작은 자막 창</button>
            <button className="minor" aria-pressed={overlay.shielded} disabled={overlay.hiding}
              title="작은 창을 내 화면에서도 숨깁니다. 메인 창은 계속 표시됩니다."
              onClick={() => void overlay.toggleShield()}>{overlay.hiding ? "숨기는 중…" : overlay.shielded ? "숨김 해제" : "공유 전 숨기기"}</button>
          </>}
          {busy ? <>
            <button className={phase === "paused" ? "primary" : "minor"}
              disabled={phase !== "capturing" && phase !== "paused"}
              onClick={() => void pauseOrResume(phase === "capturing")}>
              {phase === "paused" || phase === "resuming" ? "재개" : "일시정지"}
            </button>
            <button className="stop-live" onClick={() => void stop()} disabled={phase === "stopping"}>중지</button>
          </> : <>
            {stoppedAt > 0 && <button className="minor" disabled={savingArchive}
              title="화면을 비웁니다. 이전 자막은 자막 기록에서 열 수 있습니다."
              onClick={prepareNextSession}>다음 자막 준비</button>}
            <button ref={startButton} className="primary" disabled={!readyToStart}
              aria-describedby={setupNotice ? "live-setup-notice" : affectedPermission ? "live-permission-notice" : undefined}
              onClick={() => void start()}>자막 시작</button>
          </>}
        </div>
      </div>
      {processingReady && (dataNotice
        ? <p className="live-privacy external live-data-notice"><b>외부 전송 · OpenAI</b> {dataNotice}</p>
        : <p className="live-privacy"><strong>이 Mac에서 처리</strong> · {crossLanguage?"음성과 자막을 기기에서 전사·번역합니다.":"음성을 기기에서 전사합니다."}</p>)}
      {hasCaptionPanel && overlay.shielded && <p className="overlay-note" role="status">
        작은 창을 숨겼습니다. 메인 창은 계속 보입니다. 공유를 마치면 숨김을 해제하고 작은 창을 다시 여세요.
      </p>}
      {overlay.passThrough && <div className="overlay-note" role="status">
        마우스 클릭이 작은 창 뒤로 전달됩니다.
        <button className="minor" onClick={overlay.toggleMouse}>마우스 통과 해제</button>
      </div>}
      {overlay.conflict && <p className="overlay-note" role="status">
        단축키를 등록하지 못했습니다. 다른 앱과의 충돌을 확인하거나 화면 버튼을 사용하세요.
      </p>}
      {overlay.error && <p className="error" role="alert">{overlay.error}</p>}
      {!busy && affectedPermission && permissionMessage && (
        <SetupNotice id="live-permission-notice" message={permissionMessage}>
          <PrivacySettingsButton key={affectedPermission} pane={affectedPermission}
            label={affectedPermission === "microphone" ? "마이크 설정 열기" : "시스템 오디오 설정 열기"} />
        </SetupNotice>
      )}
      {!busy && setupNotice && (
        <SetupNotice id="live-setup-notice" message={setupNotice.message}>
          {setupNotice.action === "retry" && <button className="minor" onClick={event => {
            if (event.detail === 0) document.getElementById("live-workspace-title")?.focus();
            setSetup(null);
            setSetupFailed(false);
            setSetupAttempt(attempt => attempt + 1);
          }}>다시 확인</button>}
          {setupNotice.action === "models" && <button className="minor" onClick={onOpenModels}>모델 안내</button>}
          {setupNotice.action === "settings" && <button className="minor" onClick={onOpenModelSettings}>번역 모델 설정</button>}
        </SetupNotice>
      )}
      {!busy ? (
        <details className="live-settings">
          <summary>
            <span className="live-settings-title">자막 옵션</span>
            <span className="live-settings-current">
              <span>{sourceLabel[source]}</span>
              <span>{directionLabels[direction]}</span>
              <span>
                {!canSelectEngine ? liveAsrModels.openai_realtime.name
                  : engine ? liveEngineLabel[engine] : `자동 (${automaticLabel})`}
              </span>
              {translationModel && <span>번역 · {translationModel}</span>}
              {audio.token && <span>M4A 녹음 켜짐</span>}
              {canUseGlossary && choice && <span>용어집 · {choice.name}</span>}
            </span>
          </summary>
          <div className="live-settings-body">
            {canSelectEngine && !openaiTranslation && <div className="caption-modes" role="group" aria-label="성능 모드">
              <strong>성능 모드</strong>
              {([["경량", "whisper_turbo_q5", "apple"], ["기본", "whisper_turbo_fp16", "qwen_2b"],
                ["품질 우선", "whisper_turbo_fp16", "qwen_4b"]] as const).map(([label, model, translator]) =>
                <button key={label} className="minor" disabled={label === "품질 우선" && !crossLanguage}
                  aria-pressed={engine === model && whisperTranslator === translator}
                  onClick={() => { updateOptions({engine:model}); onWhisperTranslatorChange(translator); }}>{label}</button>)}
              <button className="minor" aria-pressed={engine === null && whisperTranslator === "qwen_2b"}
                onClick={() => { updateOptions({engine:null}); onWhisperTranslatorChange("qwen_2b"); }}>자동</button>
            </div>}
            <div className="live-settings-fields">
              <label htmlFor="live-input">입력
                <select id="live-input" value={source} onChange={(event) => updateOptions({ source: event.target.value as Source })}>
                  {(Object.keys(sourceLabel) as Source[]).map((option) => (
                    <option key={option} value={option}>{sourceLabel[option]}</option>
                  ))}
                </select>
              </label>
              <label htmlFor="live-direction">자막 언어
                <select id="live-direction" value={direction} onChange={(event) => updateOptions({ direction: event.target.value as LiveDirection })}>
                  {(Object.keys(directionLabels) as LiveDirection[]).map((option) => (
                    <option key={option} value={option}>{directionLabels[option]}</option>
                  ))}
                </select>
              </label>
              {canUseGlossary && glossaries.glossaries.length > 0 && <label htmlFor="session-glossary">이번 회의 용어집
                <select id="session-glossary" value={nextGlossary ?? "@default"}
                  onChange={event => setNextGlossary(event.target.value === "@default" ? null : event.target.value)}>
                  <option value="@default">기본값 · {preferred?.name ?? "사용 안 함"}</option>
                  <option value="">이번만 사용 안 함</option>
                  {glossaries.glossaries.map(g => <option key={g.id} value={g.id}>{g.name}</option>)}
                </select>
              </label>}
            </div>
            <details className="advanced-options">
              <summary>고급 설정 · 인식 엔진, 번역, 용어집</summary>
              <div className="live-settings-fields">
              {canSelectEngine && <label htmlFor="live-engine">음성 인식 엔진
                <select id="live-engine" value={engine ?? ""}
                  onChange={(event) => updateOptions({ engine: (event.target.value as LiveEngine) || null })}>
                  <option value="">자동 ({automaticLabel})</option>
                  {(Object.keys(liveEngineLabel) as LiveEngine[]).map((option) => (
                    <option key={option} value={option}>
                      {liveEngineLabel[option]} ({liveAsrModels[option].profile})
                      {installationNeeded[option] && " (설치 필요)"}
                    </option>
                  ))}
                </select>
              </label>}
              {setup?.supported && chooseTranslator && <label htmlFor="live-whisper-translator">자막 번역
                <select id="live-whisper-translator" value={whisperTranslator}
                  onChange={event => onWhisperTranslatorChange(event.target.value as WhisperTranslator)}>
                  <option value="qwen_2b">Qwen 3.5 2B (기본 · 오프라인)</option>
                  <option value="apple">Apple 기기 내 번역 (저메모리)</option>
                  <option value="qwen_4b">Qwen 3.5 4B (기술 용어·문맥)</option>
                  <option value="common">앱 공통 모델 사용 ({liveTranslationModel})</option>
                </select>
              </label>}
            </div>
            {!chooseTranslator && <p className="asr-status">{translationModel ? `번역 모델 · ${translationModel}` : "음성 인식만 사용"}</p>}
            {canSelectEngine && engineInfo && <>
              <p className="asr-status">
                {engineInfo.runtime} · {engineInfo.disk}{engineInfo.peakRss !== "미측정" && ` · M5 측정 최대 RSS ${engineInfo.peakRss}`}
              </p>
            </>}
            {canUseGlossary && <LiveGlossaryControls value={glossaries} onChange={onGlossariesChange} onUseOnce={setNextGlossary} />}
            {canUseGlossary && !usesCohere && glossaryText && <label className="hint-mode">
              <input type="checkbox" checked={glossaryHints} disabled={hintTooLong} onChange={e => changeHints(e.target.checked)} />
              Whisper 인식 힌트도 사용
              <small>{choice?.whisperHints !== undefined ? choice.name + " · " : "일반 용어집 공통 · "}
                {hintTooLong ? "힌트가 길어 인식 후 표기만 교정합니다." : glossaryHints ? "주변 단어도 달라질 수 있습니다." : "인식 후 표기만 교정합니다."}</small>
            </label>}
            {usesCohere && <p className="asr-status">{direction === "ko-ko"
              ? "인증·데이터베이스 용어 일부를 문맥에 맞춰 정리합니다. 직접 등록한 표기가 우선입니다."
              : `인식이 끝난 뒤 ${crossLanguage ? "원문과 번역" : "원문"}에 등록된 표기를 적용합니다.`}</p>}
            {hasCaptionPanel && !overlay.conflict && <p className="model">
              단축키 · ⌃⌥⌘C 작은 창 표시·숨기기 · ⌃⌥⌘P 일시정지·재개 · ⌃⌥⌘M 마우스 통과 · ⌃⌥⌘B 최근 확정 발언 중요 표시
            </p>}
            </details>
            {audio.option}
            <MeetingOptions meetings={meetings} />
          </div>
        </details>
      ) : (
        <div className="live-session-status">
          <span className="live-session-phase" role="status">
            {phase === "capturing" && <img src="/brand/mascot/listening.png" alt="" />}
            {status} {audio.status && <strong>{audio.status}</strong>}
          </span>
          <span className="live-settings-current">
            <span>{sourceLabel[source]}</span>
            <span>{directionLabels[direction]}</span>
            {sessionEngine && <span>{liveEngineLabel[sessionEngine]}</span>}
            {active.current?.glossaryName && <span>용어집 · {active.current.glossaryName}</span>}
            {openaiTranscription && <span>{liveAsrModels.openai_realtime.name}</span>}
            {translationModel && <span>번역 · {translationModel}</span>}
          </span>
          {source === "both" && <label className="fold-echo" title="두 입력에 1.5초 안에 같은 발언이 들어오면 두 번째 줄을 접습니다. 원본은 모두 저장합니다.">
            <input type="checkbox" checked={foldEchoes} onChange={e=>setFoldEchoes(e.target.checked)}/>겹친 자막 접기
          </label>}
          {startedAt > 0 && visible && <span className="live-timing"><Elapsed start={startedAt}/>
            {latency !== undefined && ` · 최근 ${crossLanguage ? "번역" : "전사"} 지연 ${(latency/1000).toFixed(2)}초`}
            {meetings.prefs.saveOnStop && " · 종료 시 저장"}</span>}
          {phase === "capturing" && visible && <InputLevels source={source} levels={levels} />}
        </div>
      )}
      {!busy && meetings.job && !removedLibraryNumbers.has(meetings.job.number) && <JobStatus meetings={meetings} onOpen={onOpenLibrary}/>}
      {audio.receipt}
      {bindingError && <p className="error" role="alert">{bindingError}</p>}
      {saveError && <p className="error" role="alert">종료 시 보관함 저장 실패 · {saveError} 보관함 저장 버튼으로 다시 시도할 수 있습니다.</p>}
      {readerError && <p className="error live-error" role="alert">
        <img className="live-state-mascot" src="/brand/mascot/error.png" alt="" />{readerError}
      </p>}
      {busy && skips.count > 0 && <p className="model" role="status">처리가 밀려 일부 구간을 건너뛰었습니다.</p>}
      {!busy && sessionId && stoppedAt > 0 && captions.finalized === 0 && (
        <section className="meeting-result" role="status">
          <header>
            <h2>회의 종료</h2>
            <span>총 {captionTimestamp(Math.max(0, stoppedAt - startedAt))}</span>
            <span>자막 0줄</span>
          </header>
          <p>확정된 자막이 없어 저장된 기록이 없습니다. 입력과 소리 막대를 확인해 주세요.</p>
          {skips.count > 0 && <p>건너뜀 알림 {skips.count}회 · {skips.recent.map(captionTimestamp).join(" · ")}</p>}
        </section>
      )}
      <SaveLiveCaptions key={sessionGeneration} visible={visible} automatic={automatic} id={sessionId} ready={captions.finalized > 0}
        captionVersion={captions.version} finished={!busy} onSavingChange={saving => {
          if (viewGeneration.current === sessionGeneration) setSavingArchive(saving);
        }} onSaved={() => {
          if (viewGeneration.current === sessionGeneration) setSaveError("");
          onLibrarySaved();
        }}
        onOpenSaved={onOpenLibrary} removedLibraryNumbers={removedLibraryNumbers}>
        {(controls, saved, saving) => <>
          {!busy && stoppedAt > 0 && sessionId && captions.finalized > 0 &&
            <MeetingResult active={visible} key={sessionId} id={sessionId} durationMs={Math.max(0, stoppedAt - startedAt)} meetings={meetings} saved={saved} saving={saving}
              marks={marks.ids?.size} skips={skips} onOpen={onOpenLibrary} />}
          <section className="caption-reader live-reader" aria-labelledby="live-reader-title">
            <div className="caption-reader-toolbar">
              <h2 id="live-reader-title">자막 {captionView.count > 0 && <span className="caption-total">{captionView.count.toLocaleString()}줄</span>}</h2>
              <div className="caption-actions">
                <LiveCopyCaptions id={sessionId} ready={captions.finalized > 0} />
                {controls}
              </div>
            </div>
            <BookmarkContext.Provider value={marks}>
              <CaptionTerms value={glossaries} onChange={onGlossariesChange}>
                <LiveCaptionList rows={captions.recent} liveWindow={captionView} liveSession={{ id: sessionId, generation: sessionGeneration, finalized: captions.finalized, visible }} busy={busy && phase !== "paused"} />
              </CaptionTerms>
            </BookmarkContext.Provider>
          </section>
        </>}
      </SaveLiveCaptions>
    </section>
  );
}
