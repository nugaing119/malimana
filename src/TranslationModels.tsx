import type { OpenAiStatus } from "./OpenAiSettings";
import { whisperTranslatorLabel, type WhisperTranslator } from "./whisper-translation";

export function translationModelRoutes(
  settings: OpenAiStatus["settings"] | null,
  text: string,
  common: string,
  preferencesUnavailable: boolean,
  whisperTranslator: WhisperTranslator,
) {
  if (!settings) {
    const status = preferencesUnavailable ? "처리 설정 확인 실패" : "처리 설정 확인 중…";
    return { text: status, selection: status, rest: status, live: status, whisper: null, liveDetail: "" };
  }
  const cloud = `OpenAI ${settings.text_model}`;
  const realtime = settings.live_translation && settings.live_transcription;
  return {
    text: settings.text_translation ? cloud : text,
    selection: settings.selection_translation ? cloud : common,
    rest: settings.rest_translation ? cloud : common,
    live: realtime ? "OpenAI gpt-realtime-translate" : settings.live_translation ? cloud : common,
    whisper: !settings.live_transcription && !settings.live_translation
      ? (whisperTranslator === "common" ? common : whisperTranslatorLabel[whisperTranslator]) : null,
    liveDetail: realtime ? "한국어·영어 오디오를 실시간으로 번역합니다."
      : settings.live_transcription ? "OpenAI로 인식한 한국어·영어 전사문을 로컬에서 번역합니다."
      : settings.live_translation ? "Whisper·Cohere 자막에 적용됩니다. Apple 음성 인식은 기기에서 번역합니다."
      : "Apple 음성 인식은 기기에서 번역합니다.",
  };
}

export type TranslationModelRoutes = ReturnType<typeof translationModelRoutes>;

export function TranslationModels({ routes }: { routes: TranslationModelRoutes }) {
  return (
    <section className="translation-models" aria-label="기능별 번역 모델">
      <h2>기능별 번역 모델</h2>
      <dl>
        <div><dt>텍스트 번역</dt><dd>{routes.text}</dd></div>
        <div><dt>드래그 번역</dt><dd>{routes.selection}</dd></div>
        <div>
          <dt>실시간 자막 번역</dt>
          <dd>{routes.whisper ? <>Whisper · {routes.whisper}<small>Cohere · {routes.live}</small></> : routes.live}
            {routes.liveDetail && <small>{routes.liveDetail}</small>}</dd>
        </div>
        <div><dt>REST 텍스트 번역</dt><dd>{routes.rest}</dd></div>
      </dl>
    </section>
  );
}
