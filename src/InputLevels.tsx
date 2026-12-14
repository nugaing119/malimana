import { useEffect, useState, type RefObject } from "react";
import { inputLabel, type AudioInput, type Source } from "./LiveCaptionHistory";

export type Signal = { level: number; lastSound: number; lastCaption: number };
export function emptyLevels(): Record<AudioInput, Signal> {
  const now = performance.now();
  return {
    microphone: { level: 0, lastSound: now, lastCaption: now },
    system: { level: 0, lastSound: now, lastCaption: now },
  };
}

type Levels = RefObject<Record<AudioInput, Signal>>;

function InputMeter({ input, levels }: { input: AudioInput; levels: Levels }) {
  const [level, setLevel] = useState(0);
  const [unrecognized, setUnrecognized] = useState(false);
  const [quiet, setQuiet] = useState(false);
  useEffect(() => {
    const update = () => {
      const signal = levels.current[input];
      const elapsed = performance.now() - signal.lastSound;
      setLevel(elapsed > 800 ? 0 : signal.level);
      setQuiet(elapsed >= 10_000);
      setUnrecognized(elapsed < 10000 && signal.lastSound - signal.lastCaption >= 15000);
    };
    update();
    const timer = window.setInterval(update, 150);
    return () => window.clearInterval(timer);
  }, [input, levels]);
  return (
    <span className="input-meter">
      {inputLabel[input]}
      <meter min={0} max={100} value={level} aria-label={inputLabel[input]} />
      <span>{level > 0 ? "입력 중" : "대기 중"}</span>
      {unrecognized && (
        <span className="input-hint" role="status">
          소리는 들어오지만 자막이 확정되지 않았습니다. 말소리와 자막 언어를 확인하고 배경음을 줄여 보세요.
        </span>
      )}
      {quiet && (
        <span className="input-hint" role="status">
          {input === "system"
            ? "소리가 감지되지 않습니다. 이 Mac에서 재생 중인지, 시스템 오디오 권한이 있는지 확인하세요."
            : "소리가 감지되지 않습니다. 마이크 음소거와 입력 장치를 확인하세요."}
        </span>
      )}
    </span>
  );
}

export function InputLevels({ source, levels }: { source: Source; levels: Levels }) {
  return (
    <div className="input-levels">
      {source !== "system" && <InputMeter input="microphone" levels={levels} />}
      {source !== "microphone" && <InputMeter input="system" levels={levels} />}
    </div>
  );
}
