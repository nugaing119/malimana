export const whisperTranslatorLabel = {
  apple: "Apple 기기 내 번역",
  qwen_2b: "Qwen 3.5 2B",
  qwen_4b: "Qwen 3.5 4B",
  common: "앱 공통 모델",
} as const;
export type WhisperTranslator = keyof typeof whisperTranslatorLabel;
export const qwen2bFile = "Qwen3.5-2B-Q4_K_M.gguf";
export const qwen4bFile = "Qwen3.5-4B-Q4_K_M.gguf";
export const whisperTranslatorKey = "malimana.live-whisper-translator";

export function loadWhisperTranslator(): WhisperTranslator {
  try {
    const saved = localStorage.getItem(whisperTranslatorKey);
    return saved === "apple" || saved === "qwen_4b" || saved === "common" ? saved : "qwen_2b";
  } catch {
    return "qwen_2b";
  }
}
