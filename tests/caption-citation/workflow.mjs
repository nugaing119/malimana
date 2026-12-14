// The runner provides fixtureUrl and taskName in the Ego Browser runtime.
const task = await taskSpace(taskName);
console.log(`Caption citation test browser space ${task.spaceId}`);
const page = task.page("p1");
await page.cdp("Emulation.setDeviceMetricsOverride", { width: 1020, height: 720, deviceScaleFactor: 1, mobile: false });
await page.goto(fixtureUrl + "?setup");
const setup = await page.evaluate(async () => {
  const wait = async (check, message) => {
    const deadline = Date.now() + 4000;
    while (!check()) {
      if (Date.now() > deadline) throw new Error(message);
      await new Promise(resolve => setTimeout(resolve, 20));
    }
  };
  const panel = () => document.querySelector(".caption-setup");
  const action = text => [...panel()?.querySelectorAll("button") ?? []].find(b => b.textContent.includes(text) && !b.disabled);
  try {
    await wait(()=>panel()?.textContent.includes("설치 공간 부족")&&panel().textContent.includes("차단됨"),"setup diagnostics");
    if(action("Q5 설치")) throw new Error("Install offered on full disk");
    window.captionCitationFixture.diskSpace=72000000000;
    action("다시 확인").click();
    await wait(() => panel()?.textContent.includes("8 GB") && action("Q5 설치"), "Missing 8 GB recommendation.");
    action("Q5 설치").click();
    await wait(() => panel()?.textContent.includes("설치됨") && action("다시 확인"), "Missing language pack guidance.");
    if (!action("실시간 자막 열기")) throw new Error("Missing pack blocked access to manual options.");
    window.captionCitationFixture.translationPackReady = true;
    action("다시 확인").click();
    await wait(() => panel()?.textContent.includes("준비 완료") && action("실시간 자막 열기"), "Setup failed to recheck translation.");
    if(action("실시간 자막 열기").getBoundingClientRect().bottom>innerHeight) throw new Error("First launch action clipped at default height");
    action("실시간 자막 열기").click();
    await wait(() => document.querySelector("#live-engine")?.selectedOptions[0]?.textContent.includes("Turbo Q5")
      && document.querySelector("#live-input")?.value === "system"
      && document.querySelector(".live-heading-actions .primary:not(:disabled)"), "Installed Q5 did not become usable.");
    await wait(()=>document.querySelector(".live-privacy")?.textContent.includes("이 Mac에서 처리"),"missing local processing notice");
    if (window.captionCitationFixture.sessionCalls.starts) throw new Error("Setup started recording.");
    return {passed:true};
  } catch (error) { return {passed:false, message:String(error)}; }
});
if (setup.passed) await page.goto(fixtureUrl);

const inputChecks = !setup.passed ? setup : await page.evaluate(async () => {
  async function waitFor(check, description, timeout = 5000) {
    const deadline = Date.now() + timeout;
    while (Date.now() < deadline) {
      if (check()) return;
      await new Promise(resolve => setTimeout(resolve, 20));
    }
    throw new Error(description);
  }
  function button(scope, title) {
    return [...document.querySelectorAll(scope)].find(control => control.textContent.trim() === title && !control.disabled && control.getClientRects().length);
  }
  function click(scope, title) {
    const control = button(scope, title);
    if (!control) throw new Error(`Button is unavailable: ${title}`);
    control.click();
  }

  try {
    const fixture = window.captionCitationFixture;
    await waitFor(() => button(".work-tab", "실시간 자막"), "Live caption tab did not load.");
    if (document.querySelector(".app-chrome .brand")?.textContent.trim() !== "Malimana") throw new Error("Malimana wordmark missing");
    if (document.querySelector(".caption-setup")) throw new Error("Completed setup returned on reload.");
    await waitFor(() => document.querySelector(".translation-workspace"), "Existing user startup changed.");
    click(".work-tab", "홈");
    await waitFor(() => button(".home-workspace button", "자막 설정 안내"), "Missing setup link.");
    click(".home-workspace button", "자막 설정 안내");
    await waitFor(() => document.querySelector(".caption-setup")?.textContent.includes("16 GB") &&
      document.querySelector(".caption-setup")?.textContent.includes("FP16"), "Missing FP16 recommendation.");
    if (document.activeElement?.id !== "setup-title") throw new Error("Setup heading was not focused.");
    click(".caption-setup button", "나중에 설정");
    await waitFor(() => document.activeElement?.id === "open-caption-setup", "Setup did not return keyboard focus.");
    click(".work-tab", "모델 안내");
    await waitFor(() => document.querySelector(".model-storage")?.textContent.includes("2개 설치됨 · 모델 파일 합계 4.02 GB"), "Installed model file size did not match the fixture.");
    if (!document.body.textContent.includes("Windows용 Malimana")) throw new Error("Model guide uses the wrong product name");
    const installQ5 = document.querySelector('button[aria-label="Whisper Turbo Q5 설치"]');
    if (!installQ5 || installQ5.disabled) throw new Error("Turbo Q5 is missing from model management.");
    installQ5.click();
    await waitFor(() => document.querySelector(".model-storage")?.textContent.includes("3개 설치됨"), "Turbo Q5 installation was not reflected.");
    click(".work-tab", "홈");
    await waitFor(() => document.querySelector(".home-recent p")?.textContent.includes("저장하면"), "Empty recent library did not load.");
    document.querySelector(".home-launch").click();
    await waitFor(() => button(".live-heading-actions button", "자막 시작"), "Live caption start did not become ready.");
    document.querySelector(".live-settings summary").click();
    document.querySelector(".advanced-options summary").click();
    const choose = (select, value) => {
      select.value = value;
      select.dispatchEvent(new Event("change", { bubbles: true }));
    };
    const languages = document.querySelector("#live-direction");
    if (languages?.value !== "ko-ko" || document.querySelector("#live-whisper-translator")) {
      throw new Error("A new profile must open with Korean transcription.");
    }
    fixture.translationPackReady = false;
    choose(languages, "en-ko");
    await waitFor(() => document.querySelector("#live-whisper-translator") &&
      button(".live-heading-actions button", "자막 시작"), "English to Korean translation did not become ready.");
    const translator = document.querySelector("#live-whisper-translator");
    if (translator?.value !== "qwen_2b") throw new Error("A new profile did not use bundled translation.");
    choose(languages, "ko-en");
    await waitFor(() => document.querySelector("#live-whisper-translator")?.value === "qwen_2b" &&
      button(".live-heading-actions button", "자막 시작"), "Korean to English required an Apple language pack.");
    fixture.translationPackReady = true;
    choose(translator, "apple");
    await waitFor(() => document.querySelector('#live-engine option[value="apple_speech"]')?.textContent.includes("설치 필요") &&
      button(".live-heading-actions button", "자막 시작"), "Whisper + Apple translation did not distinguish the speech pack from the translation pack.");
    const engine = document.querySelector("#live-engine");
    if (engine.value !== "" || !engine.selectedOptions[0].textContent.includes("Turbo FP16")) throw new Error("Q5 replaced the automatic FP16 default.");
    choose(engine, "whisper_turbo_q5");
    await waitFor(() => JSON.parse(localStorage.getItem("malimana.live-caption-options") ?? "{}").engine === "whisper_turbo_q5" &&
      button(".live-heading-actions button", "자막 시작"), "Turbo Q5 could not be selected and saved.");
    choose(translator, "qwen_4b");
    await waitFor(() => document.querySelector("#live-setup-notice")?.textContent.includes("Qwen 3.5 4B 모델을 설치") &&
      localStorage.getItem("malimana.live-whisper-translator") === "qwen_4b", "Qwen 4B did not check its own model or persist the selection.");
    fixture.translationPackReady = false;
    choose(translator, "apple");
    await waitFor(() => document.querySelector("#live-setup-notice")?.textContent.includes("번역 팩을 받거나") &&
      !button(".live-heading-actions button", "자막 시작"), "A missing Apple translation pack did not block starting.");
    choose(languages, "ko-ko");
    await waitFor(() => !document.querySelector("#live-whisper-translator") && button(".live-heading-actions button", "자막 시작"), "Same-language captions unexpectedly required a translator.");
    fixture.translationPackReady = true;
    choose(languages, "ko-en");
    await waitFor(() => document.querySelector("#live-whisper-translator")?.value === "apple" && button(".live-heading-actions button", "자막 시작"), "Apple was not restored for bilingual captions.");
    const recording = document.querySelector("#live-record");
    if (!recording || recording.checked) throw new Error("Recording must initially be off.");
    recording.click();
    await waitFor(() => !recording.disabled && !recording.checked, "Cancelled folder selection enabled audio.");
    fixture.audioChoice = {token:"once", displayPath:"/회의 자료"};
    recording.click();
    await waitFor(() => recording.checked && document.querySelector(".record-option").textContent.includes("/회의 자료"), "Recording destination missing.");
    const source = document.querySelector("#live-input");
    if (!source) throw new Error("The live input control is missing.");
    source.value = "both";
    source.dispatchEvent(new Event("change", { bubbles: true }));
    await waitFor(() => document.querySelector(".live-settings-current").textContent.includes("둘 다"), "Both inputs could not be selected.");
    click(".live-heading-actions button", "자막 시작");
    await waitFor(() => button(".live-heading-actions button", "중지"), "The sample session did not start.");
    if (!document.querySelector(".live-session-status").textContent.includes("녹음 중")) throw new Error("No recording indicator.");
    fixture.signal("system", 70);
    fixture.signal("microphone", 30);
    await waitFor(() => document.querySelector('meter[aria-label="시스템 소리"]')?.value === 70 &&
      document.querySelector('meter[aria-label="마이크"]')?.value === 30, "Input meters mixed sources.");
    await waitFor(() => document.querySelector(".input-hint")?.textContent.includes("마이크") &&
      document.querySelector(".input-levels")?.textContent.includes("시스템 오디오 권한"),
      "Silence did not expose per-source guidance.", 12000);
    fixture.signal("system", 85);
    await waitFor(() => document.querySelectorAll(".input-hint").length === 1 &&
      document.querySelector(".input-hint")?.textContent.includes("마이크"), "A signal cleared the other input warning.");
    // Leave the ten-second silence check in its own bounded browser evaluation.
    fixture.actions = {waitFor,button,click};
    return {passed:true};
  } catch(error) {return {passed:false,message:String(error)};}
});
const saved = !inputChecks.passed ? inputChecks : await page.evaluate(async () => {
  try {
    const fixture = window.captionCitationFixture;
    const {waitFor,button,click}=fixture.actions;
    fixture.seedPreviousArchive();
    fixture.agentAccess={key:"TEST",socket:"test",executable:"mock",shared_library:{number:41,revision:1,title:"이전 네트워크 점검"}};
    fixture.draftTicket={request_id:"older",document_type:null,ready:false};
    click(".work-tab", "보관함");
    await waitFor(() => document.querySelector("#library-item-41:not(:disabled)") && document.querySelector(".library-live-status")?.textContent.includes("마이크 + 시스템 소리 · 듣는 중 · 녹음 중"),
      "The library did not open alongside active capture.");
    const oldStatus=()=>document.querySelector("#library-item-41")?.innerText;
    await waitFor(()=>oldStatus()?.includes("작성 대기"),"Missing pending document while capturing");
    fixture.draftTicket.ready=true;
    await waitFor(()=>oldStatus()?.includes("초안 도착"),"Previous draft did not arrive while capturing");
    fixture.agentAccess=null;
    fixture.draftTicket=null;
    document.querySelector("#library-item-41").click();
    await waitFor(() => document.querySelector(".library-title")?.textContent.includes("이전 네트워크 점검"), "The earlier record did not open.");
    fixture.appendNextCaption(false);
    await new Promise(requestAnimationFrame);
    fixture.completeTranslation(120);
    const archivedText = document.querySelector(".archive-reader").textContent;
    if (!archivedText.includes("이전 연결 지연은 10ms") || archivedText.includes("후속 기술 설명")) throw new Error("Live events leaked into the archived record.");
    if(document.querySelector(".edit-saved-line,.edit-workspace")||performance.getEntriesByType("resource").some(r=>/CaptionEditor|ParticipantManager/.test(r.name)))throw new Error("Correction UI loaded while live");
    click(".library-live-status button", "실시간 자막으로 돌아가기");
    await waitFor(() => document.activeElement?.id === "live-workspace-title" &&
      document.querySelector(".live-caption-announcement")?.textContent.includes("Later technical notes 1"), "The same live session did not show the background translation.");
    click(".live-heading-actions button", "일시정지");
    await waitFor(() => button(".live-heading-actions button", "재개"), "The live session did not pause.");
    if (document.querySelector(".input-levels")) throw new Error("Stale meter after pause.");
    click(".work-tab", "보관함");
    await waitFor(() => document.querySelector(".library-live-status")?.textContent.includes("일시정지됨 · 녹음 일시정지") &&
      document.querySelector(".library-title")?.textContent.includes("이전 네트워크 점검"), "Paused capture did not preserve the open record.");
    click(".work-tab", "실시간 자막");
    await waitFor(() => button(".live-heading-actions button", "재개"), "The live tab did not reopen the paused session.");
    click(".live-heading-actions button", "재개");
    await waitFor(() => button(".live-heading-actions button", "일시정지"), "Returning from the library did not preserve pause/resume.");
    if (fixture.sessionCalls.starts !== 1 || fixture.sessionCalls.stops !== 0) throw new Error("Library navigation restarted or stopped capture.");
    const scroller = document.querySelector(".live-reader .live-captions");
    const atLatest = () => scroller.scrollHeight > scroller.clientHeight &&
      scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight < 3;
    const returnButton = () => document.querySelector(".live-reader .caption-return-latest");
    await waitFor(atLatest, "Starting captions did not follow the latest line.");
    scroller.focus();
    scroller.scrollTop = 0;
    await waitFor(() => returnButton()?.textContent.includes("최신 자막"), "Reading earlier lines did not expose a return button.");
    fixture.sendPreview(121);
    fixture.sendPreview(121, "다음 설명");
    await waitFor(() => document.querySelector(".live-caption-announcement")?.textContent.includes("다음 설명"),
      "The revised interim caption was not delivered.");
    if (returnButton().textContent.includes("새 자막")) throw new Error("Interim revisions counted as new captions.");
    fixture.discardPreview(121);
    await waitFor(() => !document.querySelector(".live-caption-announcement").textContent.includes("다음 설명"),
      "Discarded preview did not clear.");
    if (returnButton().textContent.includes("새 자막")) throw new Error("Discarded preview counted as a new caption.");
    click(".work-tab", "보관함");
    await waitFor(() => button(".library-live-status button", "실시간 자막으로 돌아가기"), "Could not browse while reading earlier captions.");
    fixture.appendNextCaption();
    fixture.appendNextCaption();
    fixture.appendNextCaption();
    await new Promise(requestAnimationFrame);
    click(".library-live-status button", "실시간 자막으로 돌아가기");
    await waitFor(() => returnButton()?.textContent.includes("새 자막 3개"), "Three finalized captions did not count exactly once each.");
    if (scroller.scrollTop > 2) throw new Error("Incoming captions moved the earlier reading position.");
    returnButton().focus();
    returnButton().click();
    await waitFor(() => atLatest() && !returnButton() && document.activeElement === scroller,
      "Returning did not restore the latest caption and keyboard focus.");
    click(".caption-actions button", "보관함에 저장");
    const saveStatus = () => [...document.querySelectorAll(".live-reader [role=status]")].map(el => el.textContent).join(" ");
    await waitFor(() => saveStatus().includes("#0042 · 34줄 저장됨"), "The first archive receipt did not show the actual saved count.");
    click(".live-reader button", "보관함에서 열기");
    await waitFor(() => document.querySelector(".library-title")?.textContent.includes("#0042") &&
      document.querySelector(".library-detail-header .record-meta")?.textContent.includes("번역 · Apple 기기 내 번역") &&
      document.querySelector(".library-live-status"), "The freshly saved snapshot did not open during capture.");
    click(".library-live-status button", "실시간 자막으로 돌아가기");
    await waitFor(() => atLatest() && !returnButton(), "Returning did not restore live following.");
    scroller.scrollTop = 0;
    await waitFor(() => returnButton()?.textContent.includes("최신 자막"), "Scrolling up did not start a fresh count.");
    fixture.sendPreview();
    await new Promise(requestAnimationFrame);
    if (button(".caption-actions button", "최신 내용으로 갱신")) throw new Error("An interim caption marked the archive stale.");
    fixture.completeTranslation();
    await waitFor(() => button(".caption-actions button", "최신 내용으로 갱신"), "Late translation did not mark a same-count save stale.");
    if (returnButton()?.textContent.includes("새 자막") || scroller.scrollTop > 2) throw new Error("A delayed translation interrupted reading.");
    scroller.scrollTop = scroller.scrollHeight;
    await waitFor(() => atLatest() && !returnButton(), "Scrolling down manually did not resume following.");
    fixture.failNextSave();
    click(".caption-actions button", "최신 내용으로 갱신");
    await waitFor(() => document.querySelector(".live-reader [role=alert]")?.textContent.includes("시험 저장 실패") &&
      saveStatus().includes("34줄 저장됨") && button(".caption-actions button", "최신 내용으로 갱신"), "A failed refresh lost the last successful save.");
    click(".caption-actions button", "최신 내용으로 갱신");
    await waitFor(() => fixture.savePending, "Second save did not start.");
    fixture.finishRacingSave();
    await waitFor(() => button(".caption-actions button", "최신 내용으로 갱신") && saveStatus().includes("34줄 저장됨"),
      "A caption received while saving was incorrectly marked saved.");
    await waitFor(() => atLatest() && !returnButton(), "New captions stopped following after the return action.");
    fixture.deferStop();
    click(".live-heading-actions button", "중지");
    click(".work-tab", "보관함");
    await waitFor(() => document.querySelector(".library-live-status")?.textContent.includes("마지막 자막"), "Finishing state was not shown in the library.");
    fixture.finishStopping();
    await waitFor(() => document.querySelector(".library-live-status")?.textContent.includes("세션이 끝났습니다."), "The library did not announce session completion.");
    click(".library-live-status button", "실시간 자막으로 돌아가기");
    await waitFor(() => button(".live-heading-actions button", "자막 시작"), "The sample session did not stop.");
    await waitFor(() => document.querySelector("#live-record")?.disabled && document.body.textContent.includes("이전 녹음을 저장 중"), "Lost pending recording.");
    if (!button(".live-heading-actions button", "다음 자막 준비")) throw new Error("Next-session action missing after stop.");
    fixture.finishAudio();
    await waitFor(() => !document.querySelector("#live-record")?.disabled && document.querySelector(".audio-receipt"), "Missing late completion.");
    if (document.querySelector("#live-record").checked || !document.querySelector(".audio-receipt")?.textContent.includes("교육.m4a")) throw new Error("Saved audio missing or recording consent reused.");
    click(".audio-receipt button", "Finder에서 보기");
    await waitFor(() => fixture.revealed, "Saved recording could not be located.");
    click(".caption-actions button", "최신 내용으로 갱신");
    await waitFor(() => saveStatus().includes("#0042 · 35줄 저장됨") && !saveStatus().includes("이후 자막 변경됨"), "The updated record did not cover all rows.");
    await waitFor(() => button(".caption-actions button", "보관함에서 열기"), "The saved session did not offer a library link.");
    click(".caption-actions button", "보관함에서 열기");
    await waitFor(() => document.querySelector(".library-title")?.textContent.includes("#0042"), "The saved archive did not open.");

    click(".work-tab", "홈");
    await waitFor(() => document.querySelector(".home-recent li button")?.textContent.includes("기술 회의 기록"), "Home did not list the saved record.");
    document.querySelector(".home-recent li button").click();
    await waitFor(() => document.querySelector('.work-tab[data-view="library"][aria-pressed=true]') &&
      document.querySelector('.archive-reader [aria-label="입력 소리 필터"]')?.offsetWidth > 0 &&
      document.querySelector(".library-export button:not(:disabled)"), "Recent record did not open.");
    const filter = document.querySelector('.archive-reader [aria-label="입력 소리 필터"]');
    filter.value = "microphone";
    filter.dispatchEvent(new Event("change", { bubbles: true }));
    await waitFor(() => document.querySelectorAll(".archive-reader .live-caption-item").length === 1 &&
      document.querySelector(".archive-reader .live-caption-item")?.textContent.includes("배포를 시작합니다"), "Input filter selected the wrong caption.");
    document.querySelector('.archive-reader button[aria-label="발언 순번 104 출처 복사"]').click();
    await waitFor(() => fixture.clipboard.at(-1) === "#0042, 버전 3, 발언 순번 104", "Direct citation copy failed.");
    const format = document.querySelector(".library-export select");
    if (!format) throw new Error("The export format control is missing.");
    format.value = "json";
    format.dispatchEvent(new Event("change", { bubbles: true }));
    click(".library-export button", "내보내기");
    await waitFor(() => document.querySelector('dialog[open] input[aria-label="파일 이름"]')?.value.endsWith("_마이크"),"microphone filename");
    click("dialog[open] button", "파일 저장");
    await waitFor(() => fixture.exportsRequested.at(-1)?.format === "json" && fixture.exportsRequested.at(-1)?.input === "microphone",
      "Filtered JSON export included the wrong input.");
    click(".archive-reader button", "마이크 자막 복사");
    await waitFor(() => fixture.clipboard.at(-1)?.includes("Deploy after approval."), "Mic copy omitted its caption.");
    if (fixture.clipboard.at(-1).includes("Approval is still pending.")) throw new Error("Filtered copy included system audio.");
    const scope = document.querySelector(".caption-transfer-scope select");
    scope.value = "all";
    scope.dispatchEvent(new Event("change", { bubbles: true }));
    await waitFor(() => button(".archive-reader button", "전체 자막 복사"), "The whole-record copy scope did not activate.");
    click(".archive-reader button", "전체 자막 복사");
    await waitFor(() => fixture.clipboard.at(-1)?.includes("Approval is still pending."), "Full copy omitted system audio.");
    click(".library-export button", "내보내기");
    await waitFor(() => document.querySelector('dialog[open] input[aria-label="파일 이름"]')?.value.endsWith("_s03"),"full caption filename");
    click("dialog[open] button", "파일 저장");
    await waitFor(() => fixture.exportsRequested.at(-1)?.format === "json" && fixture.exportsRequested.at(-1)?.input === null,
      "Whole-record export retained the microphone filter.");
    filter.value = "all";
    filter.dispatchEvent(new Event("change", { bubbles: true }));
    await waitFor(() => document.querySelectorAll(".archive-reader .live-caption-item").length > 1, "Resetting input filter failed.");

    click(".archive-reader .caption-view-options button", "번역만");
    await waitFor(() => document.querySelector(".archive-reader .caption-text [lang=en]") &&
      !document.querySelector(".archive-reader .caption-text [lang=ko]"), "The translation-only view did not switch.");

    const search = document.querySelector(".archive-reader input[type=search]");
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(search, "승인");
    search.dispatchEvent(new Event("input", { bubbles: true }));
    await waitFor(() => document.querySelector('.archive-reader [aria-current="true"]')?.textContent.includes("승인을 아직 받지 못했습니다."),
      "The first matching caption was not selected.");
    click(".caption-search-actions button", "다음");
    await waitFor(() => document.querySelector('.archive-reader [aria-current="true"]')?.textContent.includes("승인을 받은 뒤 배포를 시작합니다."),
      "The second caption at the same timestamp was not selected.");

    const sourceOption = [...document.querySelectorAll(".archive-reader label")].find(label => label.textContent.trim() === "출처 포함");
    sourceOption.querySelector("input").click();
    await new Promise(requestAnimationFrame);
    click(".caption-search button", "이 자막 복사");
    await waitFor(() => fixture.clipboard.length === 4, "The selected caption was not written to the test clipboard.");
    const copied = fixture.clipboard.at(-1);
    const expected = "보관함 #0042, 버전 3\n기록 제목 기술 회의 기록\n\n[00:01:30] 마이크 발언 순번 104\n승인을 받은 뒤 배포를 시작합니다.\nDeploy after approval.";
    if (copied !== expected) throw new Error("The copied record, revision, sequence, or caption differs from the saved fixture.");
    const [, number, revision] = /^보관함 (#\d+), 버전 (\d+)$/m.exec(copied);
    const [, sequence] = /발언 순번 (\d+)$/m.exec(copied);
    click(".library-detail-actions button", "목록으로");
    await waitFor(() => button(".library-workspace button", "출처로 열기"), "The library list did not reopen.");
    if (fixture.errors.length) throw new Error(fixture.errors.join("\n"));
    return { passed: true, citation: `${number}, 버전 ${revision}, 발언 순번 ${sequence}` };
  } catch (failure) {
    return { passed: false, message: String(failure) };
  }
});

let result = saved;
if (saved.passed) {
  await page.cdp("Emulation.setDeviceMetricsOverride", { width: 660, height: 580, deviceScaleFactor: 1, mobile: false });
  result = await page.evaluate(async citation => {
    async function waitFor(check, description) {
      const deadline = Date.now() + 5000;
      while (Date.now() < deadline) {
        if (check()) return;
        await new Promise(resolve => setTimeout(resolve, 20));
      }
      throw new Error(description);
    }
    function click(scope, title) {
      const control = [...document.querySelectorAll(scope)].find(button => button.textContent.trim() === title && !button.disabled);
      if (!control) throw new Error(`Button is unavailable: ${title}`);
      control.click();
    }
    async function openFromCitation() {
      click(".library-workspace button", "출처로 열기");
      const input = document.querySelector('dialog[open] textarea');
      Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value").set.call(input, citation);
      input.dispatchEvent(new Event("input", { bubbles: true }));
      await waitFor(() => !document.querySelector('dialog[open] button[type="submit"]').disabled, "The citation could not be submitted.");
      input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
    }
    function correctCaptionInView() {
      const target = document.querySelector('.archive-reader [aria-current="true"]');
      if (!target?.textContent.includes("승인을 받은 뒤 배포를 시작합니다.") ||
          !target.textContent.includes("Deploy after approval.")) return false;
      const timestamp = target.querySelector(".caption-time");
      const viewport = document.querySelector(".archive-reader .live-captions")?.getBoundingClientRect();
      if (!viewport || timestamp?.textContent !== "00:01:30") return false;
      const captionText = [...target.querySelectorAll(".caption-text [lang]")];
      return captionText.length === 2 && [timestamp, ...captionText].every(element => {
        const bounds = element.getBoundingClientRect();
        return bounds.top >= viewport.top - 2 && bounds.bottom <= Math.min(viewport.bottom + 2, innerHeight);
      });
    }

    try {
      await openFromCitation();
      await waitFor(correctCaptionInView, "Pasting the copied citation did not reveal the exact caption.");
      if (!document.activeElement?.textContent.includes("발언 순번 104")) {
        throw new Error("Citation feedback did not receive focus.");
      }
      click(".library-detail-actions button", "목록으로");
      await waitFor(() => document.activeElement?.textContent.trim() === "출처로 열기", "Returning did not restore focus to the citation button.");
      citation += " · 교정본 2 · 종료 00:01:30";
      window.captionCitationFixture.advanceRevision();
      await openFromCitation();
      await waitFor(() => document.querySelector("dialog[open] [role=status]")?.textContent.includes("인용 버전 3 / 현재 버전 4"),
        "The changed saved revision did not require confirmation.");
      if (document.querySelector(".archive-reader")) throw new Error("A newer snapshot opened before confirmation.");
      if (document.activeElement?.textContent.trim() !== "현재 버전에서 확인") {
        throw new Error("Revision confirmation did not receive focus.");
      }
      click("dialog[open] button", "현재 버전에서 확인");
      await waitFor(() => correctCaptionInView() &&
        document.querySelector(".library-title")?.textContent.includes("갱신된 기술 회의 기록") &&
        [...document.querySelectorAll(".library-detail-header .record-meta span")].some(value => value.textContent === "버전 4") &&
        document.querySelector(".library-citation-note")?.textContent.includes("인용 버전 3 / 현재 버전 4"),
      "The confirmed revision did not open the same caption with both revisions visible.");
      if(!document.querySelector(".library-citation-note")?.innerText.includes("교정본 2")) throw new Error("Missing cited correction");
      if (!document.activeElement?.textContent.includes("발언 순번 104")) {
        throw new Error("The confirmed caption did not receive citation focus.");
      }
      const scrollers = document.querySelectorAll(".workspace-content, .archive-reader .live-captions");
      if ([...scrollers].some(scroller => scroller.scrollWidth > scroller.clientWidth + 1)) {
        throw new Error("The narrow archive layout overflows.");
      }
      if (window.captionCitationFixture.errors.length) throw new Error(window.captionCitationFixture.errors.join("\n"));
      return { passed: true, message: "Setup, model selection, input levels, silence and live capture during library browsing, background translations, pause/finish, reading position, archive transfers and citation reopening passed." };
    } catch (failure) {
      return { passed: false, message: String(failure) };
    }
  }, saved.citation);
}

if (result.passed) {
  await page.goto(fixtureUrl + "?long");
  const long = await page.evaluate(async () => {
    const wait = async (predicate, message) => {
      const until = performance.now() + 6500;
      while (!predicate()) {
        if (performance.now() > until) throw new Error(message);
        await new Promise(resolve => setTimeout(resolve, 25));
      }
    };
    const btn = label => [...document.querySelectorAll("button")].find(item =>
      item.textContent.trim() === label && !item.disabled && item.getClientRects().length);
    try {
      await wait(() => btn("실시간 자막"), "The long-session tab did not load.");
      btn("실시간 자막").click();
      await wait(() => btn("자막 시작"), "The long session could not start.");
      if (document.querySelector("#live-engine").value !== "whisper_turbo_q5") throw new Error("Manual Q5 choice lost on reload.");
      btn("자막 시작").click();
      const fixture = window.captionCitationFixture;
      await wait(() => fixture.sessionCalls.starts === 1, "Long session did not start.");
      fixture.addLongCaptions();
      const viewport = () => document.querySelector(".live-reader .live-captions");
      await wait(() => viewport()?.innerText.includes("Technical line 650."), "The latest of 650 lines was missing.");
      await wait(() => viewport().scrollHeight - viewport().scrollTop - viewport().clientHeight < 3, "Long session did not settle at the latest line.");
      const firstRendered = viewport().querySelector(".live-caption-item");
      if (Number(firstRendered.getAttribute("aria-posinset")) > 1 && !parseFloat(getComputedStyle(firstRendered).borderTopWidth))
        throw new Error("A virtualized line lost its separator and changed height at the edge.");
      // A scrollbar jump can occur as focus-mode captions are still being remeasured.
      const frames = async n => { while (n-- > 0) await new Promise(requestAnimationFrame); };
      btn("집중 모드").click();
      await frames(3);
      window.dispatchEvent(new KeyboardEvent("keydown", { key:"Escape" }));
      await frames(2);
      viewport().scrollTop = 0;
      await frames(7);
      await wait(() => viewport().scrollTop < 3 && viewport().innerText.includes("Technical line 1."), "Focus resize undid a scroll to the first line.");
      viewport().dispatchEvent(new KeyboardEvent("keydown", {key:"End",bubbles:true}));
      await wait(() => viewport()?.innerText.includes("Technical line 650."), "End after resize");
      viewport().dispatchEvent(new KeyboardEvent("keydown", { key: "Home", bubbles: true }));
      viewport().scrollTop = 0;
      await wait(() => viewport()?.innerText.includes("Technical line 1."), "The first caption was unreachable.");
      fixture.showLatePreview();
      await wait(() => viewport().querySelector(".live-caption-item")?.innerText.includes("진행 중인 첫 발언"),
        "A late first microphone preview appeared after earlier system captions.");
      fixture.translateFirst(true);
      await wait(() => viewport()?.innerText.includes("Revised first line."), "Older page lost a late translation.");
      fixture.translateFirst(false);
      fixture.copyGesture = true;
      btn("전체 자막 복사").click();
      fixture.copyGesture = false;
      await wait(() => fixture.clipboard.at(-1)?.includes("Committed during copy."), "Full copy missed a committed translation.");
      const copy = fixture.clipboard.at(-1);
      if (copy.split("\n\n").length !== 650 || !copy.endsWith("Technical line 650.")) throw new Error("Full copy lost caption rows.");
      fixture.pauseForSleep();
      await wait(() => btn("재개") && document.querySelector(".live-session-phase")?.textContent.includes("자동으로 일시정지"), "Sleep did not expose a paused session.");
      window.dispatchEvent(new Event("focus"));
      btn("보관함에 저장").click();
      await wait(() => document.querySelector(".live-reader")?.textContent.includes("650줄 저장됨"), "Archive omitted old captions.");
      if (!btn("재개") || fixture.sessionCalls.resumes !== 0 || fixture.sessionCalls.stops !== 0)
        throw new Error("Saving or waking resumed or stopped capture.");
      fixture.denyNextResume();
      btn("재개").click();
      await wait(() => btn("재개") && document.querySelector(".live-error")?.textContent.includes("마이크 입력"), "A failed resume lost the paused session.");
      btn("재개").click();
      await wait(() => btn("일시정지") && fixture.sessionCalls.resumes === 1, "Explicit resume did not reopen capture.");
      if (fixture.sessionCalls.starts !== 1) throw new Error("Resume created a new session.");
      btn("중지").click();
      await wait(() => btn("자막 시작"), "Long session did not finish.");
      btn("자막 기록").click();
      await wait(() => document.querySelector(".caption-history li button"), "Long recording was missing from history.");
      document.querySelector(".caption-history li button").click();
      await wait(() => btn("이 기록 삭제"), "Long recording could not be opened.");
      const spelling=()=>document.querySelector(".caption-history .recognized-text");
      await wait(() => spelling(), "Missing pre-normalization speech in local history.");
      if (spelling().open) throw new Error("Source comparison must start folded.");
      spelling().querySelector("summary").click();
      await wait(() => spelling()?.open && spelling().innerText.includes("억세 토큰"), "Missing original recognition.");
      const overlap = () => document.querySelector(".caption-history .boundary-review");
      await wait(() => overlap()?.textContent.includes("앞 발언 #2"), "Boundary review must identify the earlier sequence.");
      overlap().querySelector("summary").click();
      await wait(() => overlap()?.open && overlap().innerText.includes("기술 발언 1번"), "Wrong previous caption.");
      if (copy.includes("억세 토큰")) throw new Error("Recognition text entered caption copy.");
      btn("이 기록 삭제").click();
      await wait(() => btn("이 기록 삭제 확인"), "Delete confirmation did not open.");
      btn("이 기록 삭제 확인").click();
      await wait(() => btn("실시간 자막으로 돌아가기"), "Deletion did not return to the empty history.");
      btn("실시간 자막으로 돌아가기").click();
      await wait(() => document.querySelector(".live-reader") && !document.querySelector(".caption-total"), "Deleted session remained in live reader.");
      return {passed:true};
    } catch (e) {
      const list = document.querySelector(".live-reader .live-captions");
      return {passed:false, message:[String(e), list?.scrollTop, list?.scrollHeight, list?.innerText.slice(0,180),
        document.querySelector(".live-reader [role=alert]")?.textContent].join(" | ")};
    }
  });
  if (!long.passed) result = long;
  else result.message += " 650-row scroll, late correction, full clipboard, save during system pause, resume retry and deletion passed.";
}

if (result.passed) {
  await page.goto(fixtureUrl + "?meeting");
  // Keep the same tab and user state across bounded browser evaluations.
  const meetingStep = async stage => {
    async function wait(check, label) {
      const until = Date.now() + 5000;
      while (!check()) {
        if (Date.now() > until) throw new Error(label + " · " + document.body.innerText.slice(-400));
        await new Promise(resolve => setTimeout(resolve, 20));
      }
    }
    const button = text => [...document.querySelectorAll("button")].find(b =>
      !b.disabled && b.getClientRects().length && b.textContent.trim() === text);
    async function click(text) { await wait(()=>button(text), text); button(text).click(); }
    try {
      const set=Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,"value").set;
      function choose(element,value){
        element.value=value; element.dispatchEvent(new Event("change",{bubbles:true}));
      }
      function typeIn(element,value){
        set.call(element,value);element.dispatchEvent(new Event("input",{bubbles:true}));
      }
      const dialog=()=>document.querySelector(".library-dialog[open]");
      const versions=()=>document.querySelector('[aria-label="회의록 버전"]');
      if (stage === 0) {
      await click("실시간 자막");
      await wait(()=>document.querySelector(".live-settings summary"),"live settings");
      document.querySelector(".live-settings summary").click();
      const auto=document.querySelector(".meeting-options input");
      const mode=document.querySelector(".meeting-options select");
      if (document.querySelectorAll(".meeting-options input").length !== 1 ||
          !auto.labels[0].textContent.includes("종료할 때 보관함에 저장")) throw new Error("Expected only save on stop.");
      if(auto.checked || mode || document.querySelector(".meeting-options input:checked")) throw new Error("Changed opt-in defaults.");
      auto.click();
      await click("품질 우선");
      await wait(()=>document.querySelector("#live-whisper-translator")?.value==="qwen_4b","quality");
      await click("경량");
      await wait(()=>document.querySelector("#live-engine")?.value==="whisper_turbo_q5","light");
      await click("자막 시작");
      await wait(()=>document.querySelector(".live-timing")?.textContent.includes("종료 시 저장"),"recording");
      const { overlay, sessionCalls } = window.captionCitationFixture;
      await wait(() => overlay.keys, "shortcut registration");
      const shortcut = name => overlay.keys.onmessage(name);
      shortcut("toggle");
      await wait(() => overlay.frame?.previous?.length === 4, "recent captions");
      const visible = [...overlay.frame.previous, overlay.frame.caption].map(c => c.sequence);
      if (visible.join(",") !== "25,26,27,28,87") throw new Error("Overlay included a pending or duplicate line.");
      const phaseIs = name => document.querySelector(".live-session-phase")?.textContent.includes(name);
      await wait(() => phaseIs("번역 중"), "translation status");
      await click("다크 모드");
      await wait(() => document.documentElement.dataset.theme === "dark" && localStorage.getItem("malimana.appearance")==="dark", "theme");
      await click("집중 모드");
      await wait(() => !document.querySelector(".app-chrome").getClientRects().length && button("중지"), "focus");
      window.dispatchEvent(new KeyboardEvent("keydown", {key:"Escape"}));
      await wait(() => button("집중 모드") && document.querySelector(".app-chrome").getClientRects().length, "focus exit");
      await wait(() => button("★ 최근 발언"), "bookmark ready");
      shortcut("bookmark");
      await wait(() => button("중요 발언 1") && document.querySelector('.caption-star[aria-label="발언 104 중요 표시"][aria-pressed=true]'), "bookmark pending translation");
      const list = document.querySelector(".live-reader .live-captions");
      list.scrollTop = 0;
      const star = () => list.querySelector('.caption-star[aria-label="발언 1 중요 표시"]');
      await wait(() => star() && !star().disabled, "first line");
      star().click();
      await click("중요 발언 2");
      await wait(() => document.querySelectorAll(".open-mark").length === 2, "marked lines");
      document.querySelector(".open-mark").click();
      await wait(() => list.querySelector('li[aria-current=true] .caption-star[aria-label="발언 1 중요 표시"]'), "go to first bookmark");
      list.dispatchEvent(new KeyboardEvent("keydown",{key:"End",bubbles:true}));
      await wait(() => !document.querySelector(".caption-return-latest") && list.scrollHeight-list.clientHeight-list.scrollTop<5, "End key");
      await click("중요 발언 2");
      await wait(() => document.querySelectorAll(".open-mark").length===2, "bookmark refresh");
      await wait(() => phaseIs("번역 지연"), "late translation status");
      window.captionCitationFixture.completeTranslation();
      await wait(() => document.querySelector(".marked-row:last-child")?.innerText.includes("Deploy after approval."), "translation reached open list");
      document.querySelector(".mark-tools dialog header button").click();
      window.captionCitationFixture.confirmOlder();
      await wait(() => document.querySelector('.caption-star[aria-label="발언 99 중요 표시"]'),"out-of-order line");
      shortcut("bookmark");
      await wait(() => document.querySelector('.caption-star[aria-label="발언 99 중요 표시"][aria-pressed=true]'),"recent confirmation order");
      await click("★ 최근 발언");
      await wait(() => button("중요 발언 2"), "undo latest");

      await wait(() => phaseIs("듣는 중"), "listening status");
      window.captionCitationFixture.sendPreview();
      await wait(() => phaseIs("인식 중"), "recognition status");
      window.captionCitationFixture.discardPreview(124);
      await wait(() => phaseIs("듣는 중"), "listening after preview");
      shortcut("mouse");
      await click("마우스 통과 해제");
      await wait(() => !overlay.mouse, "mouse control restoration");
      shortcut("pause");
      await wait(() => button("재개"), "shortcut pause");
      shortcut("pause");
      await wait(() => button("일시정지"), "shortcut resume");
      await click("공유 전 숨기기");
      await wait(() => !overlay.frame && button("숨김 해제"), "hide for sharing");
      shortcut("toggle");
      await new Promise(requestAnimationFrame);
      if (overlay.opens !== 1 || sessionCalls.stops) throw new Error("Hidden window reopened or capture stopped.");
      await click("숨김 해제");
      await wait(() => button("공유 전 숨기기"), "unblock");
      shortcut("toggle");
      await wait(() => overlay.opens === 2, "open after sharing");
      overlay.controls.onmessage("shielded");
      await click("숨김 해제");
      await click("중지");
      await wait(()=>button("보관함에서 열기"),"post-session save");
      if(sessionCalls.generated || button("회의록 생성"))throw new Error("Unexpected local generation");
        return {passed:true};
      }
      if (stage === 1) {
      await click("보관함에서 열기");
      await wait(()=>document.querySelector(".library-notes summary"),"minutes missing");
      document.querySelector(".library-notes summary").click();
      await wait(()=>document.querySelector(".library-notes")?.innerText.includes("시험 결정"),"evidence");
      await wait(()=>document.querySelector(".library-notes .important-tag") && document.querySelector(".archive-reader .mark-open")?.textContent.includes("2"),"saved marks");
      await wait(()=>document.querySelector(".archive-reader .add-caption-term"),"term action");
      document.querySelector(".archive-reader .add-caption-term").click();
      await wait(()=>document.querySelector(".quick-term[open]"),"term dialog");
      const fields=document.querySelectorAll(".quick-term input");
      for(const [index,text] of ["기술 회의","기술회의","Tech meeting"].entries()) {
        set.call(fields[index],text);
        fields[index].dispatchEvent(new Event("input",{bubbles:true}));
      }
      await click("교정 미리보기");
      await wait(()=>document.querySelector(".term-preview")?.textContent.includes("기술회의"),"preview");
      await click("용어 저장");
      await wait(()=>document.querySelector(".refinement-panel select")?.selectedOptions[0]?.textContent==="개인 사전","saved glossary");
      await click("정밀 번역 시작");
      await wait(()=>document.querySelector(".caption-comparison")?.innerText.includes("Refined 1") &&
        document.querySelector(".quality-warning"), "first refinement");
      function checkComparisonLayout(){
        for(const row of document.querySelectorAll(".archive-reader .caption-comparison")){
          const pane=row.closest(".caption-pane").getBoundingClientRect();
          const rect=row.getBoundingClientRect();
          if(!rect.height||rect.bottom>pane.bottom+1||rect.right>pane.right+1||row.scrollWidth>row.clientWidth+1)
            throw new Error("clipped caption comparison");
        }
      }
      checkComparisonLayout();
      await click("새 정밀본 만들기");
      await wait(()=>document.querySelector(".caption-comparison")?.innerText.includes("Refined 2"),"second refinement");
      checkComparisonLayout();
      const sel=document.querySelectorAll(".refinement-panel select")[1];
      sel.value="1";sel.dispatchEvent(new Event("change",{bubbles:true}));
      await wait(()=>document.querySelector(".caption-comparison")?.innerText.includes("Refined 1"),"restore first edition");
      await click("정밀본 전체 복사");
      await wait(()=>window.captionCitationFixture.clipboard.at(-1)?.includes("Refined 1") &&
        window.captionCitationFixture.clipboard.at(-1)?.includes("[기존 번역] Sample technical meeting caption 2"),"refined clipboard");
      sel.value="0";sel.dispatchEvent(new Event("change",{bubbles:true}));
      await wait(()=>!document.querySelector(".caption-comparison") &&
        document.querySelector(".archive-reader .caption-text")?.textContent.includes("기술 회의"), "untouched original");
      await click("회의록 편집");
      await wait(dialog,"editor");
      await wait(()=>dialog().querySelector(".note-entry .evidence-toggle"),"evidence control");
      const toggleEvidence=()=>dialog().querySelector(".note-entry .evidence-toggle");
      if(toggleEvidence().getAttribute("aria-expanded")!=="false" || !toggleEvidence().textContent.includes("근거 3개"))throw new Error("missing collapsed summary");
      toggleEvidence().click();
      await wait(()=>dialog().querySelectorAll(".extra-evidence").length===2,"related evidence missing");
      dialog().querySelector(".extra-evidence button").click();
      await wait(()=>dialog().querySelectorAll(".extra-evidence").length===1,"remove evidence");
      if(!toggleEvidence().textContent.includes("근거 2개"))throw new Error("stale evidence count");
      toggleEvidence().click();
      typeIn([...dialog().querySelectorAll("label")].find(el=>el.innerText.includes("참석자")).querySelector("input"),"민지");
      await click("새 버전 저장");
      await wait(()=>versions().value==="2"&&document.querySelector(".library-notes").innerText.includes("민지"),"save edit");
      if(document.querySelectorAll(".library-notes .evidence").length!==2)throw new Error("edited evidence");
      choose(versions(),"1");
      await click("새 버전으로 복원");
      await wait(()=>versions().value==="3","restore");
      await wait(()=>document.querySelectorAll(".library-notes .evidence").length===3,"restore evidence");
      document.querySelectorAll(".library-notes .evidence")[1].click();
      await wait(()=>document.querySelector(".archive-reader .caption-search-status").innerText.includes("발언 순번 2"),"second evidence jump");
      document.querySelector(".library-notes .evidence").click();
      await wait(()=>document.querySelector(".archive-reader .caption-search-status").innerText.includes("발언 순번 1"),"jump");
      await wait(()=>document.activeElement.matches(".archive-reader .caption-search-status"),"evidence keyboard focus");
      const tools=document.querySelector(".library-detail-tools");
      if(tools.scrollWidth>tools.clientWidth+1)throw new Error("library tools overflow");
      const archive=document.querySelector(".archive-reader");
      const right=document.querySelector(".library-detail-tools");
      if (right.getBoundingClientRect().left>archive.getBoundingClientRect().left+100 && innerHeight>=672) {
        if(getComputedStyle(archive).position!=="sticky")throw new Error("evidence scrolls away");
      }
      await click("끝 7");
      await wait(()=>document.querySelector(".archive-reader .caption-search-status").innerText.includes("발언 순번 7"),"unverified range jump");
      await click("문서 내보내기");
      await wait(dialog,"export");
      await wait(()=>dialog().querySelector('[aria-label="파일 이름"]')?.value.endsWith("_회의록_v03"),"selected edition");
      typeIn(dialog().querySelector('[aria-label="파일 이름"]'),"팀검토_v03");
      choose(dialog().querySelector("select"),"notion");
      await wait(()=>!dialog().querySelector('[aria-label="파일 이름"]'),"no filename on Notion copy");
      window.captionCitationFixture.copyGesture=true;
      await click("Notion용 복사");
      await wait(()=>window.captionCitationFixture.clipboard.at(-1)==="# 시험 결정","notes clipboard");
      window.captionCitationFixture.copyGesture=false;
      choose(dialog().querySelector("select"),"pdf");
      await wait(()=>dialog().querySelector('[aria-label="파일 이름"]')?.value==="팀검토_v03","keep manual name after clipboard");
      choose(dialog().querySelector("select"),"json");
      choose(dialog().querySelectorAll("select")[1],"0");
      dialog().querySelectorAll('input[type="checkbox"]')[1].click();
      await wait(()=>!dialog().querySelectorAll("select")[2].disabled,"select translation");
      choose(dialog().querySelectorAll("select")[2],"2");
      await click("파일 저장");
      await wait(()=>dialog().innerText.includes("파일을 저장했습니다"),"report");
      dialog().querySelector("header button").click();
      if(versions().value!=="3" || button("초안 다시 생성")) throw new Error("Unexpected minutes version");
      await click("자막 교정");
      await wait(()=>button("오류 검사"),"correction editor");
      await click("오류 검사");
      await wait(()=>dialog().innerText.includes("인명·직함 대조")&&dialog().querySelectorAll(".edit-open").length===1,"issue list");
      const area=dialog().querySelector("textarea");
      Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype,"value").set.call(area,"기술회의 예시 발언 1");
      area.dispatchEvent(new Event("input",{bubbles:true}));
      await click("교정 저장");
      await wait(()=>dialog().innerText.includes("재번역 필요"),"invalidate old translation");
      await click("교정한 표현 등록");
      await wait(()=>document.querySelector(".quick-term[open]"),"correction glossary");
      const fields2=[...document.querySelectorAll(".quick-term input")].map(x=>x.value);
      if(!fields2.includes("기술 회의")||!fields2.includes("기술회의"))throw new Error("Missing before/after terms");
      document.querySelector(".quick-term button[type=button]").click();
      await wait(()=>!document.querySelector(".quick-term[open]"),"release glossary");
      dialog().querySelector("input[aria-label='발언 1 선택']").click();
      await click("선택 1줄 재번역");
      await wait(()=>dialog().innerText.includes("Corrected meeting"),"selected translation");
      await click("원본 복원");
      await wait(()=>dialog().innerText.includes("교정본 3"),"restore original");
      await click("수정 이력");
      await wait(()=>dialog().querySelectorAll(".edit-history button").length===3,"history list");
      dialog().querySelectorAll(".edit-history button")[1].click();
      await wait(()=>dialog().innerText.includes("교정본 4")&&dialog().innerText.includes("Corrected meeting"),"restore edit");
      dialog().querySelector("header button").click();
      await wait(()=>!dialog(),"release correction");
      await click("문서 내보내기");await wait(dialog,"corrected export dialog");
      dialog().querySelector("input[type=checkbox]").click();
      await wait(()=>!dialog().querySelectorAll("select")[2].disabled,"scope");
      choose(dialog().querySelectorAll("select")[2],"corrected");await click("파일 저장");
      await wait(()=>dialog().innerText.includes("파일을 저장했습니다"),"export corrections");
      dialog().querySelector("header button").click();
      await click("홈");await click("보관함");
      await wait(()=>versions()?.value==="3","existing version retained");
      await click("자막 교정");
      window.captionCitationFixture.deferCheck=true;
      await click("오류 검사");
      await wait(()=>!!window.captionCitationFixture.pendingCheck,"cancel test started");
      dialog().querySelector("header button").click();
      await wait(()=>!dialog()&&window.captionCitationFixture.canceled,"close releases pending job");
        return {passed:true};
      }
      await click("참석자와 발언자");
      await wait(()=>dialog()?.querySelector(".people-directory"),"participant manager");
      const attendeeInputs=dialog().querySelectorAll(".people-directory input");
      for(const [i,value] of ["한민지","팀장","기획팀"].entries())typeIn(attendeeInputs[i],value);
      await click("참석자 추가");
      const personSelect=dialog().querySelector('[aria-label="선택한 줄의 발언자"]');
      await wait(()=>personSelect.value,"first person");
      const first=personSelect.value;
      for (const n of [1,2])dialog().querySelector('[aria-label="발언 '+n+' 일괄 선택"]').click();
      await click("선택 2줄 지정");
      typeIn(attendeeInputs[0],"윤지호");await click("참석자 추가");
      await wait(()=>personSelect.value!==first,"second person");
      choose(dialog().querySelector('[aria-label="발언 3 발언자"]'),personSelect.value);
      const selector=dialog().querySelector('[aria-label="발언자 필터"]');
      choose(selector,first);
      await wait(()=>dialog().querySelectorAll(".people-row").length===2,"filter by participant");
      typeIn(dialog().querySelector(".people-filter input"),"발언 1");
      await wait(()=>dialog().querySelectorAll(".people-row").length===1,"search within speaker");
      await click("변경 저장");
      await wait(()=>!dialog(),"close participant manager");
      const speakerSearch=document.querySelector(".archive-reader .caption-search input[type=search]");
      typeIn(speakerSearch,"한민지");
      await wait(()=>document.querySelector(".archive-reader .caption-search-status").textContent.includes("1 / 2") &&
        document.querySelector(".archive-reader .caption-speaker")?.textContent.includes("한민지"),"search by assigned speaker");
      typeIn(speakerSearch,"");
      if(versions().value!=="3" || window.captionCitationFixture.sessionCalls.generated) throw new Error("Roster changed saved notes");
      await click("참석자와 발언자");
      await wait(()=>dialog()?.querySelector(".people-directory article"),"reopen roster");
      if(dialog().querySelector('[aria-label="발언 3 발언자"]').selectedOptions[0].textContent!=="윤지호")throw new Error("lost individual attribution");
      const searchSpeaker=dialog().querySelector(".people-filter input");
      typeIn(searchSpeaker,"한민지");
      await wait(()=>dialog().querySelectorAll(".people-row").length===2,"person name search");
      dialog().querySelector(".people-bulk input").click();
      await wait(()=>dialog().querySelector(".people-bulk button").textContent.includes("2줄"),"select matching rows");
      dialog().querySelector(".people-list [aria-label$='수정']").click();
      await wait(()=>dialog().querySelector(".people-directory input").value==="한민지","load participant name before editing");
      typeIn(dialog().querySelector(".people-directory input"),"김민지");
      await click("수정 적용");
      await wait(()=>dialog().querySelectorAll(".people-row").length===0&&dialog().querySelector(".people-bulk button").disabled,"clear hidden selection");
      typeIn(searchSpeaker,"");
      choose(dialog().querySelector('[aria-label="발언 입력 필터"]'),"microphone");
      await wait(()=>dialog().querySelectorAll(".people-row").length===1,"microphone filter");
      dialog().querySelector("header button").click();
      await click("버리기");
      document.querySelector(".record-labels summary").click();
      document.querySelector(".record-labels input[type=checkbox]").click();
      await click("분류 저장");
      await wait(()=>document.querySelector(".record-labels").innerText.includes("저장했습니다"),"labels");
      await click("목록으로");
      await wait(()=>document.querySelector(".archive-filters summary"),"filter");
      choose(document.querySelector(".library-search select"),"minutes");
      document.querySelector(".archive-filters summary").click();
      document.querySelector(".archive-filters input[type=checkbox]").click();
      typeIn(document.querySelector(".library-search input"),"시험 결정");
      await click("필터 적용");
      await wait(()=>document.querySelector(".library-item-title")?.innerText.includes("★"),"minutes search");
      document.querySelector(".library-ledger .record-open").click();
      await click("보관함에서 삭제");await click("휴지통으로 이동");await click("휴지통");
      await click("보관함으로 복원");
      await wait(()=>dialog().innerText.includes("복원했습니다"),"trash undo");
      dialog().querySelector("header button").click();
      await click("실시간 자막");
      if(!document.querySelector(".live-settings").open)document.querySelector(".live-settings summary").click();
      if(!document.querySelector(".advanced-options").open)document.querySelector(".advanced-options summary").click();
      await wait(()=>document.querySelector(".hint-mode input"),"hint control");
      document.querySelector(".hint-mode input").click();
      await wait(()=>JSON.parse(localStorage.getItem("malimana.live-caption-options")).glossaryHints===false,"correction-only selection");
      await click("모델 안내");
      await wait(()=>document.querySelector(".install-usage")?.innerText.includes("72 GB"),"storage numbers");
      await click("임시 파일 정리");await click("정리 확인");
      await wait(()=>document.querySelector(".install-storage")?.innerText.includes("정리 완료"),"cleanup");
      await click("삭제"); await click("삭제 확인");
      await wait(()=>document.querySelector('[aria-label="Whisper Turbo Q5 설치"]'),"model removal");
      document.querySelector('[aria-label="Whisper Turbo Q5 설치"]').click();
      await wait(()=>button("삭제"),"model reinstall");
      await click("설정"); await click("앱 정보"); await click("업데이트 ZIP 확인");
      await wait(()=>document.querySelector("#settings-version")?.textContent.includes("새 버전 0.1.52"),"update");
      if (!document.querySelector("#settings-version h2")?.textContent.startsWith("Malimana 0.1.51")) throw new Error("Missing Malimana display name and version");
      localStorage.setItem("secret","test-only");
      const archiveKey = "malimana.meeting-preferences";
      const legacy = JSON.stringify({autoSave:true,saveOnStop:false});
      localStorage.setItem(archiveKey,legacy);
      await click("업데이트 전 백업");
      await wait(()=>document.querySelector(".backup-path")?.textContent.includes("/fixture/backup"),"backup");
      const migrated = JSON.parse(window.captionCitationFixture.exported[archiveKey]);
      if ("autoSave" in migrated || !migrated.saveOnStop || "minutes" in migrated) throw new Error("Wrong final-save migration");
      window.captionCitationFixture.exported[archiveKey] = legacy;
      await click("자막 설정 복원");
      await click("설정 파일 선택");
      await wait(()=>button("복원 후 다시 열기")&&document.querySelector(".install-confirm ul")?.textContent.includes("용어집"),"restore preview");
      await click("번역 모델");await click("앱 정보");
      await wait(()=>button("복원 후 다시 열기"),"preserve preview on settings switch");
      document.querySelector(".install-confirm button:last-child").click();
      await wait(()=>!document.querySelector(".install-confirm"),"cancel restore");
      if (localStorage.getItem(archiveKey) !== legacy) throw new Error("Restore preview wrote settings");
      const originalSetting=localStorage.getItem("malimana.live-caption-options");
      window.captionCitationFixture.exported={"malimana.live-caption-options":"{}"};
      await click("자막 설정 복원");await click("설정 파일 선택");
      await wait(()=>document.querySelector(".update-protection .error")?.textContent.includes("현재 설정은 유지"),"reject empty preferences");
      if(localStorage.getItem("malimana.live-caption-options")!==originalSetting||button("복원 후 다시 열기"))throw new Error("Invalid settings were accepted");
      return {passed:true};
    } catch(error) {return {passed:false,message:String(error)};}
  };
  let meeting;
  for (const stage of [0,1,2]) {
    meeting = await page.evaluate(meetingStep,stage);
    if(!meeting.passed) break;
  }
  if (!meeting.passed) result=meeting;
  else result.message+=" Focus, theme, marked captions, jump and return, notes, overlay controls, recent lines, shortcut actions, sharing lock, meeting presets, opt-in archive, post-stop save, quick term registration, refinement history, manual correction, selection, restore, corrected export and minutes, note edits, evidence, restore, export, participant assignment and filtering, preserved notes, labels and trash, model removal/reinstall and version checks passed.";
}

if (result.passed) {
  await page.goto(fixtureUrl + "?cloud");
  const external = await page.evaluate(async()=>{
    const until=Date.now()+4500;
    const live=()=>[...document.querySelectorAll(".work-tab")].find(b=>b.textContent.trim()==="실시간 자막");
    while(!live()&&Date.now()<until)await new Promise(r=>setTimeout(r,20));
    live()?.click();
    while(!document.querySelector(".live-privacy.external")&&Date.now()<until)await new Promise(r=>setTimeout(r,20));
    return document.querySelector(".live-privacy.external")?.textContent.includes("오디오")&&!window.captionCitationFixture.sessionCalls.starts;
  });
  if(!external)result={passed:false,message:"Missing audio transfer notice before start"};
  else result.message+=" New installation, space checks, cleanup, update backup, restore preview and processing notices passed.";
}
if (result.passed) {
  await page.goto(fixtureUrl + "?recovery");
  const recovered = await page.evaluate(async () => {
    const deadline = Date.now()+5000;
    while(!document.querySelector(".recovery .primary") && Date.now()<deadline) await new Promise(resolve=>setTimeout(resolve,20));
    document.querySelector(".recovery .primary")?.click();
    while(!document.querySelector(".archive-reader-notice") && Date.now()<deadline) await new Promise(resolve=>setTimeout(resolve,20));
    return document.querySelector(".library-title")?.innerText.includes("복구한 시험 회의") &&
      document.querySelector(".archive-reader-notice")?.innerText.includes("일부") && !document.querySelector(".recovery");
  });
  if(!recovered) result={passed:false,message:"Unable to restore the interrupted meeting."};
  else result.message+=" Interrupted session recovery passed.";
}

if (result.passed) {
  const finished = await verifyMeetingResult(page, fixtureUrl);
  if (!finished.passed) result = finished;
  else result.message += " Post-stop summary and archive controls passed.";
}

if(result.passed) {
  const accuracy = await verifyAccuracy(page,fixtureUrl);
  if(!accuracy.passed) result=accuracy;
  else result.message += " " + accuracy.message;
}

if (result.passed) {
  const filters=await verifyFilters(page,fixtureUrl);
  if(!filters.passed)result=filters;
  else result.message+=" "+filters.message;
}

if (result.passed) {
  const korean = await verifyKorean(page, fixtureUrl);
  if (!korean.passed) result = korean;
  else result.message += " " + korean.message;
}

console.log("MALIMANA_CAPTION_CITATION " + JSON.stringify({ ...result, spaceId: task.spaceId }));
