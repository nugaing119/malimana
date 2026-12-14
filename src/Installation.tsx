import { normalizedArchiveSettings, archivePreferencesKey } from "./archive-preferences";
import { sourceLabel, directionLabels, liveEngineLabel } from "./LiveCaptionHistory";
import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import type { ModelInstall } from "./useModelInstall";
import type { OpenAiStatus } from "./OpenAiSettings";
import "./installation.css";

type StorageInfo = {
  freeBytes: number | null;
  records: (number | null)[];
  staleFiles: number;
  staleBytes: number;
  fp16Bytes: number;
  q5Bytes: number;
  fromImage: boolean;
};
export function size(bytes?: number | null) {
  if (bytes == null) return "확인 불가";
  if (bytes === 0) return "0 B";
  if (bytes < 1000) return bytes + " B";
  const [unit, scale] =
    bytes >= 1e9 ? (["GB", 1e9] as const) : bytes >= 1e6 ? (["MB", 1e6] as const) : (["KB", 1e3] as const);
  return (bytes / scale).toLocaleString("ko-KR", { maximumFractionDigits: 2 }) + " " + unit;
}

export function useStorage(attempt: number) {
  const [data, setData] = useState<StorageInfo>();
  const [error, fail] = useState("");
  useEffect(() => {
    let active = true;
    fail("");
    invoke<StorageInfo>("storage_status")
      .then((value) => {
        if (active) setData(value);
      })
      .catch((e) => {
        if (active) {
          setData(undefined);
          fail(failure(e));
        }
      });
    return () => {
      active = false;
    };
  }, [attempt]);
  return { data, error };
}

export function StoragePanel({ installer }: { installer: ModelInstall }) {
  const [attempt, retry] = useState(0);
  const { data, error } = useStorage(attempt);
  const [confirm, ask] = useState(false);
  const [busy, wait] = useState(false);
  const [message, notify] = useState("");
  useEffect(() => {
    retry((n) => n + 1);
    ask(false);
  }, [installer.removed, installer.job?.phase]);
  async function clean() {
    wait(true);
    notify("");
    try {
      const [count, bytes] = await invoke<[number, number]>("clean_model_temps");
      notify("임시 파일 " + count + "개 · " + size(bytes) + " 정리 완료");
    } catch (e) {
      notify(String(e));
    } finally {
      wait(false);
      ask(false);
      retry((n) => n + 1);
    }
  }
  return (
    <section className="install-storage" aria-label="저장 공간">
      <div className="install-row">
        <h2>저장 공간</h2>
        <button
          className="minor"
          disabled={busy}
          onClick={() => {
            ask(false);
            retry((n) => n + 1);
            installer.retry();
          }}
        >
          용량 새로고침
        </button>
      </div>
      {error ? (
        <p role="alert" className="error">
          {error}
        </p>
      ) : !data ? (
        <p>확인 중…</p>
      ) : (
        <>
          <dl className="install-usage">
            <div>
              <dt>사용 가능</dt>
              <dd>{size(data.freeBytes)}</dd>
            </div>
            {["번역 기록", "자막 기록", "보관함·전사"].map((label, i) => (
              <div key={label}>
                <dt>{label}</dt>
                <dd>{size(data.records[i])}</dd>
              </div>
            ))}
          </dl>
          <div className="install-row">
            <span>
              남은 다운로드 임시 파일 {data.staleFiles}개 · {size(data.staleBytes)}
            </span>
            {data.staleFiles > 0 &&
              (!confirm ? (
                <button
                  className="minor"
                  disabled={busy || installer.active || installer.changing}
                  onClick={() => ask(true)}
                >
                  임시 파일 정리
                </button>
              ) : (
                <>
                  <button
                    className="danger"
                    disabled={busy || installer.active || installer.changing}
                    onClick={() => void clean()}
                  >
                    정리 확인
                  </button>
                  <button className="minor" disabled={busy} onClick={() => ask(false)}>
                    취소
                  </button>
                </>
              ))}
          </div>
          <p className="model">
            앱 모델 폴더에서 24시간 이상 지난 다운로드 임시 파일만 정리합니다. 저장한 기록과 설치된 모델은 유지됩니다.
          </p>
        </>
      )}
      {message && <p role="status">{message}</p>}
    </section>
  );
}

type Preferences = Record<string, string>;
const GLOSSARIES = "malimana.live-glossaries";
const OPTIONS = "malimana.live-caption-options";
const TRANSLATOR = "malimana.live-whisper-translator";
const HIDDEN = "malimana.overlay.share-hidden";
export const APPEARANCE = "malimana.appearance";
const DISMISSED = "malimana.caption-setup-dismissed";
const labels: Record<string, string> = {
  [GLOSSARIES]: "개인 사전·용어집",
  [OPTIONS]: "입력·자막 언어·인식 엔진",
  [TRANSLATOR]: "자막 번역 방식",
  [archivePreferencesKey]: "종료 시 보관함 저장",
  [APPEARANCE]: "화면 테마",
  [HIDDEN]: "화면 공유 숨김",
  [DISMISSED]: "첫 실행 안내",
};
function readPrefs() {
  const result: Preferences = {};
  for (const key of Object.keys(labels)) {
    const value = localStorage.getItem(key);
    if (value !== null) result[key] = value;
  }
  return result;
}
function checkPrefs(prefs: Preferences) {
  const invalid = new Error("설정 파일의 형식 또는 값이 올바르지 않습니다. 현재 설정은 유지됩니다.");
  if (!Object.keys(prefs).length) throw new Error("복원할 자막 설정이 없습니다.");
  for (const [key, raw] of Object.entries(prefs)) {
    if (!Object.hasOwn(labels, key) || typeof raw !== "string") throw invalid;
    if (key === APPEARANCE) {
      if (!["light", "dark"].includes(raw)) throw invalid;
      continue;
    }
    if (key === TRANSLATOR) {
      if (!["apple", "common", "qwen_2b", "qwen_4b"].includes(raw)) throw invalid;
      continue;
    }
    if (key === DISMISSED || key === HIDDEN) {
      if (!["1", "0"].includes(raw)) throw invalid;
      continue;
    }
    let obj;
    try {
      obj = JSON.parse(raw);
    } catch {
      throw invalid;
    }
    if (!obj || typeof obj !== "object" || Array.isArray(obj)) throw invalid;
    if (key === OPTIONS) {
      if (
        !Object.hasOwn(sourceLabel, obj.source) ||
        !Object.hasOwn(directionLabels, obj.direction) ||
        typeof obj.source !== "string" ||
        typeof obj.direction !== "string" ||
        !(obj.engine === null || (typeof obj.engine === "string" && Object.hasOwn(liveEngineLabel, obj.engine))) ||
        typeof obj.glossaryHints !== "boolean"
      )
        throw invalid;
    }
    if (key === archivePreferencesKey) {
      try { prefs[key] = normalizedArchiveSettings(raw); } catch { throw invalid; }
    }
    if (key === GLOSSARIES) {
      if (!Array.isArray(obj.glossaries) || typeof obj.selected !== "string") throw invalid;
      const ids = new Set();
      for (const g of obj.glossaries) {
        if (!g || [g.name, g.id, g.text].some((x) => typeof x !== "string" || !x.trim()) || ids.has(g.id))
          throw invalid;
        if (g.whisperHints !== undefined && typeof g.whisperHints !== 'boolean') throw invalid;
        ids.add(g.id);
        if (g.evidence !== undefined) {
          if (!Array.isArray(g.evidence)) throw invalid;
          for (const v of g.evidence) {
            if (
              !v ||
              ![v.number, v.sequence, v.revision].every(Number.isSafeInteger) ||
              typeof v.english !== "string" ||
              typeof v.korean !== "string" ||
              (v.alias !== undefined && typeof v.alias !== "string")
            )
              throw invalid;
            v.restored = true;
          }
        }
      }
      if (obj.selected && !ids.has(obj.selected)) throw invalid;
      prefs[key] = JSON.stringify(obj);
    }
  }
}
function failure(e: unknown) {
  if (typeof e === "string") return e;
  if (e instanceof Error && /[가-힣]/.test(e.message)) return e.message;
  return "설정을 읽거나 저장하지 못했습니다. 파일 형식과 여유 공간을 확인하세요.";
}
export function useUpdateProtection(blocked: boolean, visible: boolean) {
  const [pending, setPending] = useState<Preferences>();
  const [busy, setBusy] = useState(false);
  const [error, fail] = useState("");
  const [message, notify] = useState("");
  const [confirm, ask] = useState(false);
  if(!visible)return null;
  async function pick(restore: boolean) {
    setBusy(true);
    notify("");
    fail("");
    ask(false);
    setPending(undefined);
    try {
      if (restore) {
        const prefs = await invoke<Preferences | null>("load_web_backup");
        if (!prefs) return;
        checkPrefs(prefs);
        const value = prefs[GLOSSARIES];
        if (value)
          for (const item of JSON.parse(value).glossaries)
            await invoke("validate_live_glossary", { text: item.text });
        setPending(prefs);
      } else {
        const preferences = readPrefs();
        if (preferences[archivePreferencesKey] !== undefined) {
          try { preferences[archivePreferencesKey] = normalizedArchiveSettings(preferences[archivePreferencesKey]); }
          catch { /* Keep the raw setting in the backup even if it is damaged. */ }
        }
        const path = await invoke<string | null>("backup_before_update", { preferences });
        if (path) notify("백업 완료 · " + path);
      }
    } catch (e) {
      fail(failure(e));
    } finally {
      setBusy(false);
    }
  }
  function apply() {
    if (!pending || busy || blocked) return;
    try {
      const old = readPrefs();
      const written: string[] = [];
      try {
        for (const [k, v] of Object.entries(pending)) {
          if (k === HIDDEN && old[k] === "1") continue;
          localStorage.setItem(k, v);
          written.push(k);
        }
      } catch (e) {
        for (const k of written.reverse()) {
          if (old[k] === undefined) localStorage.removeItem(k);
          else localStorage.setItem(k, old[k]);
        }
        throw e;
      }
      window.location.reload();
    } catch (e) {
      fail(failure(e));
    }
  }
  return (
    <section className="update-protection">
      <h3>업데이트 전 보호</h3>
      <p>
        저장된 번역·자막 기록과 보관함, 자막 설정·용어집, 모델 선택과 처리 설정을 새 폴더에 백업합니다. 모델 파일과
        API 키는 제외합니다.
      </p>
      <p className="model">
        암호화되지 않은 백업입니다. 접근을 제한한 폴더를 선택하세요. 업데이트할 때는 앱만 교체하고 기존 데이터 폴더는
        유지하세요.
      </p>
      <div className="install-row">
        <button className="minor" disabled={blocked || busy} onClick={() => void pick(false)}>
          업데이트 전 백업
        </button>
        <button
          className="minor"
          disabled={blocked || busy}
          onClick={() => {
            setPending(undefined);
            ask(true);
            fail("");
            notify("");
          }}
        >
          자막 설정 복원
        </button>
      </div>
      {blocked && <p className="model">현재 작업을 마친 뒤 백업·복원할 수 있습니다.</p>}
      {busy && <p role="status">처리 중…</p>}
      {(pending || confirm) && (
        <div className="install-confirm">
          <p>
            {pending
              ? "파일에 있는 자막 옵션과 용어집 등 설정 " +
                Object.keys(pending).length +
                "개를 덮어쓰고 화면을 다시 엽니다. 저장하지 않은 입력은 사라집니다."
              : "신뢰하는 백업에서 web-settings.json을 선택하세요. 보관함은 ‘보관함 → 백업과 복원’에서 library.json으로 복원하세요."}
          </p>
          {pending && (
            <ul aria-label="복원할 설정">
              {Object.keys(pending).map((key) => (
                <li key={key}>
                  {labels[key]}
                  {key === GLOSSARIES
                    ? " · " + JSON.parse(pending[GLOSSARIES]).glossaries.length + "개 (출처는 백업 당시 번호)"
                    : key === HIDDEN
                      ? " · 현재 숨김 유지"
                      : ""}
                </li>
              ))}
            </ul>
          )}
          <div className="install-row">
            <button
              className="minor"
              disabled={blocked || busy}
              onClick={() => (pending ? apply() : void pick(true))}
            >
              {pending ? "복원 후 다시 열기" : "설정 파일 선택"}
            </button>
            <button
              className="minor"
              onClick={() => {
                ask(false);
                setPending(undefined);
              }}
            >
              취소
            </button>
          </div>
        </div>
      )}
      {message && (
        <p role="status" className="backup-path">
          {message}
        </p>
      )}
      {error && (
        <p role="alert" className="error">
          {error}
        </p>
      )}
    </section>
  );
}

export function ProcessingPrivacy({ settings }: { settings: OpenAiStatus["settings"] | null }) {
  if (!settings) return <p>데이터 처리 설정을 확인할 수 없습니다.</p>;
  const items = [
    ["텍스트 번역", settings.text_translation, "입력 문장"],
    ["드래그 번역", settings.selection_translation, "선택한 문장"],
    ["REST 번역", settings.rest_translation, "요청 문장"],
    ["실시간 전사", settings.live_transcription, "오디오"],
    ["실시간 번역", settings.live_translation, settings.live_transcription ? "오디오" : "확정 자막과 문맥"],
  ] as const;
  return (
    <details className="processing-privacy">
      <summary>전사·번역 처리 위치 · {items.some(([, on]) => on) ? "OpenAI 사용 설정 있음" : "이 Mac"}</summary>
      <dl>
        {items.map(([label, on, what]) => (
          <div key={label}>
            <dt>{label}</dt>
            <dd>{on ? "OpenAI · " + what : "이 Mac"}</dd>
          </div>
        ))}
      </dl>
      <p className="model">
        실시간 자막의 언어와 인식 엔진은 자막 시작 화면에서 확인하세요.
      </p>
    </details>
  );
}
