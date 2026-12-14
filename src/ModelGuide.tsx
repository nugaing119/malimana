import {StoragePanel,size} from "./Installation";
import { useState } from "react";
import { liveAsrModels, type AsrModelGuide } from "./asr-models";
import { TranslationModels, type TranslationModelRoutes } from "./TranslationModels";
import type { ModelInstall } from "./useModelInstall";

const turbo = liveAsrModels.whisper_turbo_fp16;
const cohere = liveAsrModels.cohere_transcribe_2;
const captionComparison = [
  ["음성 인식 워커 최대 메모리", turbo.peakRss, cohere.peakRss],
  ["한→영 자막 앱과 워커의 최대 메모리", "5.45 GiB", "5.77 GiB"],
  ["첫 임시 자막까지", "1.82초", "1.37초"],
  ["발화 끝부터 원문 확정까지 (중앙값)", "1.07초", "0.36초"],
  ["한국어 파일 전사 문자 오류율", "5.75%", "4.89%"],
  ["한영 혼용 파일 전사 문자 오류율", "29.34%", "10.83%"],
  ["내장 마이크에서 보존한 숫자·기술 용어", "4개 중 4개", "4개 중 4개"],
] as const;

const localTranslationModels = {
  qwen_2b: { id: "qwen_2b", name: "Qwen3.5-2B-Q4_K_M", disk: "1.28 GB" },
  qwen_4b: { id: "qwen_4b", name: "Qwen3.5-4B-Q4_K_M", disk: "2.74 GB" },
} as const;

function ModelTable({ title, models, installer }: {
  title: string;
  models: readonly AsrModelGuide[];
  installer: ModelInstall;
}) {
  return (
    <section aria-label={title}>
      <h2>{title}</h2>
      <div className="model-guide-scroll" tabIndex={0} role="region" aria-label={`${title} 모델 비교`}>
        <table className="model-guide-table asr-model-table">
          <thead><tr><th scope="col">모델과 용도</th><th scope="col" className="model-spec-column">실행 조건</th><th scope="col" className="model-spec-column">모델 용량</th><th scope="col" className="model-spec-column">워커 최대 RSS</th><th scope="col">설치 상태</th></tr></thead>
          <tbody>
            {models.map((model) => (
              <tr key={model.id}>
                <th scope="row">
                  {model.name} <small className="model-profile">{model.profile}</small>
                  <span className="model-guide-use">{model.use}</span>
                  <span className="model-compact-spec"><span>{model.runtime}</span><span>{model.disk} / 최대 메모리 {model.peakRss}</span></span>
                </th>
                <td className="model-spec-column">{model.runtime}</td><td className="model-spec-column">{model.disk}</td><td className="model-spec-column">{model.peakRss}</td>
                <td><ModelInstallControl model={model} installer={installer} /></td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </section>
  );
}

function ModelInstallControl({ model, installer }: {
  model: { id: string; name: string };
  installer: ModelInstall;
}) {
  const [confirm, setConfirm] = useState(false);
  if (model.id === "apple_speech") return "언어 팩";
  if (model.id === "openai_realtime") return "클라우드";
  const status = installer.models?.find((item) => item.model === model.id);
  if (!status) return installer.error ? "확인 필요" : "확인 중";
  if (!status.runtimeReady) return "실행기 필요";
  if (status.installed) return <div className="model-manage">설치됨 · {size(status.installedBytes)}
    {installer.managed.includes(status.model) && (confirm ? <>
      <span>다운로드한 모델 파일을 삭제할까요? 앱에 동봉됐거나 앱 옆에 둔 모델 파일은 계속 사용할 수 있습니다.</span>
      <button className="minor" disabled={installer.active || installer.changing}
        onClick={() => { setConfirm(false); void installer.remove(status.model); }}>삭제 확인</button>
      <button className="minor" onClick={() => setConfirm(false)}>취소</button>
    </> : <button className="minor" disabled={installer.active || installer.changing}
      aria-label={`${model.name} 삭제`} onClick={() => setConfirm(true)}>삭제</button>)}
  </div>;
  return <button type="button" className="minor" aria-label={`${model.name} 설치`}
    disabled={installer.active || installer.changing}
    onClick={() => void installer.install(status.model)}>설치</button>;
}

export function InstallProgress({ installer }: { installer: ModelInstall }) {
  const { job, error, changing, active } = installer;
  if (!job) return error ? <div className="model-install-progress">
    <p className="error" role="alert">{error}</p><button className="minor" onClick={installer.retry}>다시 확인</button>
  </div> : null;
  const model = job.model === "qwen_2b" || job.model === "qwen_4b"
    ? localTranslationModels[job.model].name
    : liveAsrModels[job.model === "medium" ? "whisper_medium" : job.model].name;
  const label = job.phase === "failed" ? job.message
    : job.phase === "downloading" ? "다운로드 중"
    : job.phase === "verifying" ? "파일 검증 중"
    : job.phase === "installed" ? "설치 완료" : "설치 취소됨";
  return <div className="model-install-progress">
    <p className="model" role={job.phase === "failed" ? "alert" : "status"}>{model} · {label}</p>
    {job.phase === "downloading" && <progress aria-label={`${model} 다운로드 진행률`} value={job.received} max={job.total} />}
    {active && <button className="minor" disabled={changing} onClick={() => void installer.cancel()}>취소</button>}
    {error && <><p className="error" role="alert">{error}</p><button className="minor" onClick={installer.retry}>다시 확인</button></>}
  </div>;
}

export function ModelGuide({ routes, onOpenSettings, installer }: {
  routes: TranslationModelRoutes;
  onOpenSettings: () => void;
  installer: ModelInstall;
}) {
  const translationJob = installer.job?.model === "qwen_2b" || installer.job?.model === "qwen_4b";
  const installed = installer.models?.filter(model => model.installed);
  const totalBytes = installed?.every(model => typeof model.installedBytes === "number")
    ? installed.reduce((sum, model) => sum + (model.installedBytes ?? 0), 0) : undefined;
  return (
    <section className="model-guide" aria-label="모델 안내">
      <div className="heading">
        <h1 id="model-guide-title" tabIndex={-1}>모델 안내</h1>
        <button className="minor" onClick={onOpenSettings}>번역 모델 설정</button>
      </div>
      {totalBytes !== undefined && installed && <p className="model model-storage">
        목록의 모델 중 {installed.length}개 설치됨 · 모델 파일 합계 {(totalBytes / 1_000_000_000).toLocaleString("ko-KR", { maximumFractionDigits: 2 })} GB
      </p>}
      <StoragePanel installer={installer}/>
      <p className="workspace-note">앱 데이터 폴더의 모델을 삭제한 뒤 설치를 누르면 다시 받습니다. 보관함은 유지됩니다.</p>
      <section aria-label="로컬 번역 모델 설치">
        <h2>로컬 번역 모델 설치</h2>
        <div className="model-guide-scroll" tabIndex={0} role="region" aria-label="Qwen 번역 모델">
          <table className="model-guide-table">
            <thead><tr><th scope="col">모델</th><th scope="col">모델 용량</th><th scope="col">설치 상태</th></tr></thead>
            <tbody>
              {Object.values(localTranslationModels).map((model) => (
                <tr key={model.id}>
                  <th scope="row">{model.name}</th><td>{model.disk}</td>
                  <td><ModelInstallControl model={model} installer={installer} /></td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </section>
      {translationJob && <InstallProgress installer={installer} />}
      <p className="workspace-note">Apple Silicon Mac을 지원합니다. 실시간 Whisper 자막 워커는 macOS 26 이상이 필요합니다.</p>
      <ModelTable title="실시간 자막 음성 인식" models={Object.values(liveAsrModels)} installer={installer} />
      {!translationJob && <InstallProgress installer={installer} />}
      <p className="workspace-note">Whisper와 Cohere는 실시간 자막에서 선택한 용어집을 공유합니다.</p>
      <details className="model-measurements">
        <summary>기능별 번역 모델 확인</summary>
        <TranslationModels routes={routes} />
      </details>
      <details className="model-measurements">
        <summary>모델 용량과 메모리 측정 기준</summary>
        <p className="model">용량은 모델 파일 크기입니다. 워커 최대 RSS는 Apple M5(24 GiB, macOS 26.2)에서 음성 인식 워커가 사용한 최대 메모리입니다. Whisper Small과 Medium은 각각 공개 한국어 음성 35초와 15초, Whisper Turbo FP16·Cohere는 시스템 소리 10분, Turbo Q5는 같은 Mac에서 한국어 기술 음원 5분 리플레이로 측정했습니다.</p>
      </details>
      <details className="model-measurements">
        <summary>Whisper Turbo와 Cohere의 메모리·속도·인식 품질 비교</summary>
        <div className="model-guide-scroll" tabIndex={0} role="region" aria-label="Whisper Turbo와 Cohere 측정 결과">
          <table className="model-guide-table">
            <thead>
              <tr><th scope="col">측정 항목</th><th scope="col">{turbo.name}</th><th scope="col">{cohere.name}</th></tr>
            </thead>
            <tbody>
              {captionComparison.map(([metric, turboValue, cohereValue]) => (
                <tr key={metric}>
                  <th scope="row">{metric}</th><td>{turboValue}</td><td>{cohereValue}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
        <p className="model">메모리와 속도는 같은 한국어 기술 음원 10분을 Malimana의 시스템 소리 한→영 모드에서 측정했습니다. 메모리 합계에는 앱 본체, 음성 인식 워커, Qwen 4B 번역 워커가 포함됩니다. 이 조건에서 Turbo는 메모리를 덜 사용했고 Cohere는 자막을 더 빨리 표시했습니다.</p>
        <p className="model">문자 오류율은 별도 파일 전사에서 한국어 자연 대화 1개와 한영 혼용 발화 18개를 같은 조건으로 처리해 측정했습니다. 낮을수록 오류가 적습니다.</p>
        <p className="model">내장 마이크 시험은 용어집을 끈 상태에서 기술 안내를 모델당 한 번 읽고, 자막에서 숫자 2개와 기술 용어 2개가 보존됐는지 확인했습니다.</p>
      </details>
      <details className="model-measurements">
        <summary>로컬 자막 모델과 실행기 준비</summary>
        <p className="model">설치 버튼으로 받으면 설치된 앱은 이 Mac의 Malimana 데이터 폴더에, 개발 앱은 프로젝트의 <code>.local/models/</code>에 저장합니다. 앱 옆에 직접 준비한 모델도 사용할 수 있습니다.</p>
        <p className="model">개발 환경에서는 프로젝트 폴더에서 <code>sh scripts/prepare-asr-mac.sh live</code>로 Whisper Small과 실행기를 함께 준비할 수 있습니다. Turbo FP16 모델은 <code>sh scripts/prepare-asr-mac.sh turbo-fp16</code>으로 준비합니다.</p>
        <p className="model">Cohere 실행기와 2B Q8 모델은 <code>sh scripts/prepare-cohere-asr-mac.sh 2b</code>로 준비합니다. 개발 환경에서 음성 감지 모델이 필요한 경우 <code>sh scripts/prepare-asr-mac.sh live-engine</code>을 실행합니다.</p>
        <p className="model">Apple 음성 인식 모델이 준비되지 않은 언어는 자막 옵션에서 입력 언어나 엔진을 바꿔 주세요. 개발 빌드에 Apple 실행기를 추가하려면 <code>sh scripts/prepare-apple-speech-mac.sh</code>를 사용합니다.</p>
        <p className="model">Apple 엔진의 한영 번역은 시스템 설정 → 일반 → 언어 및 지역 → 번역 언어에서 한국어와 영어를 준비해 주세요.</p>
      </details>
      <section aria-label="Windows 지원">
        <h2>Windows 지원</h2>
        <p><strong>Windows용 Malimana는 현재 지원하지 않습니다.</strong></p>
        <ul>
          <li><strong>Whisper</strong> · whisper.cpp는 Windows 빌드를 지원합니다.</li>
          <li><strong>Apple SpeechTranscriber</strong>는 Windows에서 사용할 수 없습니다. <strong>OpenAI</strong>는 운영체제와 무관한 네트워크 API입니다.</li>
        </ul>
      </section>
    </section>
  );
}
