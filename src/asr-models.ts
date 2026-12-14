export type AsrModelGuide = {
  id: string;
  name: string;
  profile: string;
  use: string;
  runtime: string;
  disk: string;
  peakRss: string;
};

const whisperRuntime = "macOS 26+ · whisper.cpp · Metal";
// Worker RSS was sampled separately from the desktop process during live-caption tests.
export const liveAsrModels = {
  whisper_small: {
    id: "whisper_small", name: "Whisper Small Q5_1", profile: "저사양",
    use: "가벼운 로컬 자막 · 인식 중 용어집 참고", runtime: whisperRuntime,
    disk: "190 MB", peakRss: "406 MiB",
  },
  whisper_medium: {
    id: "medium", name: "Whisper Medium Q5_0", profile: "단독 인식",
    use: "로컬 자막 · 인식 중 용어집 참고", runtime: whisperRuntime,
    disk: "539 MB", peakRss: "0.87 GiB",
  },
  whisper_turbo_fp16: {
    id: "whisper_turbo_fp16", name: "Whisper Turbo FP16", profile: "기본",
    use: "기본 실시간 자막 · 인식 중 용어집 참고", runtime: whisperRuntime,
    disk: "1.62 GB", peakRss: "1.77 GiB",
  },
  whisper_turbo_q5: {
    id: "whisper_turbo_q5", name: "Whisper Turbo Q5", profile: "경량",
    use: "메모리를 줄인 Turbo 자막 · 숫자와 고유명사 인식은 FP16과 다를 수 있음",
    runtime: whisperRuntime, disk: "574 MB", peakRss: "0.78 GiB",
  },
  cohere_transcribe_2: {
    id: "cohere_transcribe_2", name: "Cohere Transcribe 2B Q8", profile: "빠른 미리보기",
    use: "영어가 섞인 한국어 음성 인식 · 인식 후 용어집으로 확정 자막과 번역의 표기를 정리",
    runtime: "macOS 26+ · CrispASR · Metal",
    disk: "2.31 GB", peakRss: "2.34 GiB",
  },
  apple_speech: {
    id: "apple_speech", name: "Apple SpeechTranscriber", profile: "Apple 전용",
    use: "Apple의 기기 내 음성 인식", runtime: "macOS 26+ · 입력 언어 음성 팩 · 한영 번역 시 번역 팩",
    disk: "언어 팩별 상이", peakRss: "미측정",
  },
  openai_realtime: {
    id: "openai_realtime", name: "OpenAI 실시간 전사", profile: "클라우드",
    use: "OpenAI 실시간 전사를 선택한 경우", runtime: "인터넷 · OpenAI API 키",
    disk: "로컬 모델 없음", peakRss: "서버 처리",
  },
} satisfies Record<string, AsrModelGuide>;
