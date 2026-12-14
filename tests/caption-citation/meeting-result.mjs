async function verifyMeetingResult(page, fixtureUrl) {
  await page.cdp("Emulation.setDeviceMetricsOverride", {
    width: 1020,
    height: 720,
    deviceScaleFactor: 1,
    mobile: false,
  });
  const testRecording = async (legacy) => {
    const wait = async (check, label) => {
      const until = Date.now() + 4000;
      while (!check()) {
        if (Date.now() > until) throw new Error(label + " · " + document.body.innerText.slice(0, 550));
        await new Promise((resolve) => setTimeout(resolve, 20));
      }
    };
    const button = (text) =>
      [...document.querySelectorAll("button")].find(
        (b) => !b.disabled && b.getClientRects().length && b.textContent.trim() === text,
      );
    const click = async (text) => {
      await wait(() => button(text), text);
      button(text).click();
    };
    const result = () => document.querySelector(".meeting-result");
    const fixture = window.captionCitationFixture;
    try {
      await click("실시간 자막");
      await click("자막 시작");
      if (legacy) {
        await click("중지");
        await wait(result, "no stop summary");
        if (fixture.sessionCalls.generated || document.querySelector(".meeting-options select"))
          throw new Error("legacy auto mode still generates minutes");
        await wait(()=>button("Codex 연결 설정"),"disconnected shortcut");
        await click("Codex 연결 설정");
        await click("MCP 켜기");
        await wait(()=>button("MCP 끄기"),"one-time connection");
        fixture.agentAccess.shared_library={number:41,revision:7,title:"다른 시험 기록"};
        await click("설정");
        await wait(()=>result()?.innerText.includes("#0041 공유 중") && button("공유 기록 확인"),"other grant");
        if(button("문서 작성 요청") || fixture.draftTicket) throw new Error("enabled replacement without approval");
        fixture.agentAccess.shared_library=null;
        await click("상태 확인");
        await wait(()=>button("문서 작성 요청") && result()?.innerText.includes("일회용"),"refreshed status");
        await click("에이전트 공유");
        await wait(() => document.activeElement?.id === "library-agent-sharing", "agent destination");
        if (fixture.selection || button("회의록 생성") || document.querySelector('[aria-label="회의록 생성 기준"]'))
          throw new Error("unapproved share or old generator");
        return { passed: true };
      }
      await click("★ 최근 발언");
      await wait(() => button("중요 발언 1"), "marked");
      await click("일시정지");
      await wait(() => button("재개"), "paused");
      if (button("다음 자막 준비")) throw new Error("A paused session can be cleared.");
      if (result() || fixture.reports) throw new Error("Report during capture or pause");
      await click("재개");
      await click("중지");
      await wait(
        () => result()?.querySelector(".result-totals")?.textContent.includes("00:10:50"),
        "finished duration",
      );
      for (const expected of [
        "자막 4줄",
        "중요 1",
        "번역 실패 1",
        "번역 누락 1",
        "반복 의심 1",
        "건너뜀",
        "보관함에 저장",
      ]) {
        if (!result().innerText.includes(expected))
          throw new Error("Missing result " + expected + " · " + result().innerText);
      }
      result().querySelector("summary").click();
      await wait(
        () => result().innerText.includes("00:00:34") && result().innerText.includes("00:00:35"),
        "timestamps before saving",
      );
      result().querySelector("summary").click();
      if (fixture.reports !== 1 || button("회의록 생성") || button("문서 내보내기"))
        throw new Error("Unsaved actions");
      fixture.failNextSave();
      await click("보관함에 저장");
      await wait(
        () => document.querySelector(".live-reader [role=alert]")?.textContent.includes("시험 저장 실패"),
        "save failure",
      );
      if (button("문서 내보내기") || button("문서 작성 요청")) throw new Error("Failed save enabled exports or draft");
      await click("보관함에 저장");
      await wait(() => button("문서 내보내기") && button("에이전트 공유") && button("자막 점검"), "saved result");
      if (fixture.reports !== 1) throw new Error("Summary recomputed on save");
      if (button("회의록 생성") || fixture.sessionCalls.generated) throw new Error("local minutes are still available");
      await click("문서 내보내기");
      const dialog = () => document.querySelector("dialog[open]");
      await wait(() => dialog()?.getAttribute("aria-label") === "문서 내보내기", "direct export");
      const select = dialog().querySelectorAll("select");
      if (select[0].value !== "docx" || select[1].value !== "0") throw new Error("Wrong minutes version");
      if(dialog().querySelector('[aria-label="비교 가능한 수치에 그래프 추가"]'))throw new Error("caption-only chart option");
      await click("파일 저장");
      await wait(
        () => fixture.exportsRequested.at(-1)?.original && !fixture.exportsRequested.at(-1)?.minutes && dialog().innerText.includes("파일을 저장했습니다"),
        "caption-only export",
      );
      await click("닫기");
      await click("제목 수정");
      const title = document.querySelector('[aria-label="보관함 제목"]');
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(title, "제품 출시 준비 회의");
      title.dispatchEvent(new Event("input", { bubbles: true }));
      await click("저장");
      await wait(() => document.querySelector(".library-title")?.innerText.includes("제품 출시 준비 회의"), "rename");
      await click("실시간 자막");
      await click("문서 내보내기");
      await wait(() => dialog()?.getAttribute("aria-label") === "문서 내보내기", "export after rename");
      await click("파일 저장");
      await wait(() => fixture.exportsRequested.length === 2, "export current revision");
      await click("닫기");
      await click("실시간 자막");
      await click("자막 점검");
      await wait(() => dialog()?.querySelector(".edit-workspace"), "direct review");
      const filter = () => dialog().querySelector('[aria-label="교정 목록 필터"]').value;
      await wait(
        () => filter() === "failed" && dialog().querySelectorAll(".edit-open").length === 1,
        "failed filter",
      );
      if (!dialog().querySelector(".edit-detail").innerText.includes("발언 5")) throw new Error("Wrong gap");
      await click("실패 1줄 재번역");
      await wait(() => dialog().innerText.includes("금요일까지 점검표를 공유하겠습니다."), "retried translation");
      if (fixture.retries.join() !== "5") throw new Error("Other lines retried");
      await click("반복 의심 1");
      await wait(
        () => filter() === "repeated" && dialog().querySelector(".edit-detail").innerText.includes("앞 발언 5"),
        "repeat link",
      );
      await click("번역 누락 1");
      await wait(
        () => filter() === "missing" && dialog().querySelector(".edit-detail").innerText.includes("발언 7"),
        "missing filter",
      );
      await click("누락 1줄 번역");
      await wait(() => dialog().innerText.includes("교정본 2"), "missing translation");
      if (fixture.retries.join() !== "5,7") throw new Error("Repeated retry");
      await click("닫기");
      await wait(() => !dialog(), "close quality");
      fixture.holdQuality = true;
      await click("자막 교정");
      await wait(() => !!fixture.pendingQuality, "pending scan");
      await click("닫기");
      await wait(() => fixture.qualityCancelled, "scan not canceled on close");
      await click("실시간 자막");
      if (!result().innerText.includes("원본 기준") || !result().innerText.includes("번역 실패 1"))
        throw new Error("Modified original summary");
      await wait(()=>result()?.innerText.includes("MCP 꺼짐") && button("Codex 연결 설정"),"no connection status");
      await click("Codex 연결 설정");
      await click("Codex 재연결 켜기");
      await click("설정");
      await wait(()=>result()?.innerText.includes("MCP 준비됨") && button("문서 작성 요청"),"missing ready state");
      if (fixture.selection || fixture.draftTicket) throw new Error("automatic grant");
      const choose=(input,value)=>{
        Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype,"value").set.call(input,value);
        input.dispatchEvent(new Event("change",{bubbles:true}));
      };
      const modes=result().querySelector('[aria-label="요청 문서 유형"]');
      if(modes?.value!=="auto"||Array.from(modes.options).map(o=>o.value).join()!=="auto,meeting,education,lecture")throw new Error("modes");
      choose(modes,"education");
      await click("문서 작성 요청");
      await wait(()=>dialog()?.querySelector('[aria-label="공유할 자막"]'),"approval missing");
      if(fixture.selection||fixture.draftTicket||!dialog().innerText.includes("#0042")||!dialog().innerText.includes("교육 노트"))throw new Error("wrong consent");
      await click("닫기");
      await wait(()=>!dialog(),"cancel consent");
      if(fixture.selection||fixture.draftTicket)throw new Error("cancelled approval still shared");
      await click("문서 작성 요청");
      await wait(()=>dialog()?.querySelector('[aria-label="공유할 자막"]'),"second approval");
      const input=dialog().querySelector("select");
      if(input.value!=="0")throw new Error("correction automatically shared");
      choose(input,"2");
      await click("공유하고 요청");
      await wait(()=>result()?.innerText.includes("$malimana") && button("요청 취소"),"waiting for delivery");
      if(!result().innerText.includes("교정본 2")||fixture.draftTicket?.document_type!=="education") throw new Error("wrong scope or mode");
      await click("요청 취소");
      await wait(()=>!fixture.draftTicket && button("문서 작성 요청"),"cancel waiting");
      await click("문서 작성 요청");
      await wait(()=>fixture.draftTicket?.document_type==="education" && button("요청 취소"),"request with existing approval");
      fixture.agentAccess.share_unavailable=true;
      await wait(()=>result()?.innerText.includes("확인 실패") && button("다시 확인"),"read failure should be retryable");
      if(button("문서 작성 요청")||!fixture.draftTicket)throw new Error("transient error lost draft");
      fixture.agentAccess.share_unavailable=false;
      fixture.agentAccess.last_request_ms=Date.now();
      await click("다시 확인");
      await wait(()=>button("요청 취소") && result().innerText.includes("Codex 연결 미확인"),"other client is not Codex");
      fixture.agentAccess.last_codex_request_ms=Date.now();
      fixture.delivered={request_id:"one",number:42,revision:fixture.selection.revision,view_id:"fixture",correction:2,document_type:"education",
        title:"설치 시험 교육",entries:[{kind:"summary",section:"goal",text:"설치 시험 일정을 확인합니다.",sequence:1}]};
      fixture.draftTicket.ready=true;
      await wait(()=>button("받은 초안 검수") && result().innerText.includes("Codex 최근 요청"),"received and connection timestamp");
      fixture.pauseReview=true;
      await click("받은 초안 검수");
      await wait(()=>fixture.resumeReview,"deferred direct review");
      await click("홈");
      fixture.pauseReview=false;
      fixture.resumeReview();
      await wait(()=>!fixture.resumeReview,"release review while away");
      if(dialog())throw new Error("hidden preview while away");
      await click("보관함");
      await wait(()=>dialog()?.querySelector(".note-entry textarea")?.value==="설치 시험 일정을 확인합니다.","open direct review");
      if(!fixture.draftTicket)throw new Error("review discarded draft");
      await click("닫기");
      await click("실시간 자막");
      const starts = fixture.sessionCalls.starts;
      const stops = fixture.sessionCalls.stops;
      await click("다음 자막 준비");
      await wait(() => !result() && !document.querySelector(".live-reader .caption-total") &&
        !document.querySelector(".live-workspace .live-timing") && !button("다음 자막 준비"), "next session is ready");
      if (fixture.sessionCalls.starts !== starts || fixture.sessionCalls.stops !== stops || !fixture.draftTicket)
        throw new Error("Preparing the next session changed capture or the previous draft.");
      if (document.activeElement !== button("자막 시작")) throw new Error("Next session did not focus Start.");
      await click("자막 기록");
      await wait(() => document.querySelector(".caption-history .record-open:not(:disabled)"), "prior history after reset");
      document.querySelector(".caption-history .record-open").click();
      await wait(() => document.querySelector(".caption-history")?.innerText.includes("Installation testing begins next week.") &&
        button("보관함에서 열기"), "old captions and library after reset");
      return { passed: true, message: "Meeting result, export, edits, scoped draft request and direct review passed" };
    } catch (e) {
      return { passed: false, message: String(e) };
    }
  };
  await page.goto(fixtureUrl + "?results&legacy");
  const migrated = await page.evaluate(testRecording, true);
  if (!migrated.passed) return migrated;
  await page.goto(fixtureUrl + "?results");
  const report = await page.evaluate(testRecording, false);
  if (!report.passed) return report;
  await page.goto(fixtureUrl + "?results");
  const unsaved = await page.evaluate(async () => {
    const button = (text) => [...document.querySelectorAll("button")].find(
      (b) => b.getClientRects().length && !b.disabled && b.textContent.trim() === text,
    );
    const wait = async (check) => {
      const deadline = Date.now() + 4500;
      while (!check() && Date.now() < deadline) await new Promise(resolve => setTimeout(resolve, 20));
      return !!check();
    };
    if (!await wait(() => button("실시간 자막"))) return false;
    button("실시간 자막").click();
    if (!await wait(() => document.querySelector(".live-settings summary"))) return false;
    document.querySelector(".live-settings summary").click();
    window.captionCitationFixture.audioChoice = {token:"once", displayPath:"/회의 자료"};
    document.querySelector("#live-record").click();
    if (!await wait(() => document.querySelector("#live-record")?.checked)) return false;
    for (const label of ["자막 시작", "중지", "다음 자막 준비"]) {
      if (!await wait(() => button(label))) return false;
      button(label).click();
    }
    if (!document.body.innerText.includes("이전 녹음을 저장 중")) return false;
    window.captionCitationFixture.finishAudio();
    if (!await wait(() => document.querySelector(".audio-receipt")?.innerText.includes("교육.m4a"))) return false;
    button("자막 기록").click();
    const record = () => document.querySelector(".caption-history .record-open:not(:disabled)");
    if (!await wait(record)) return false;
    record().click();
    return await wait(() => button("보관함에 저장") &&
      document.querySelector(".caption-history")?.innerText.includes("Installation testing begins next week.")) &&
      window.captionCitationFixture.sessionCalls.starts === 1;
  });
  if (!unsaved) return { passed: false, message: "Preparing the next session lost unsaved caption history or opened capture." };
  await page.goto(fixtureUrl + "?results&empty");
  const empty = await page.evaluate(async () => {
    const button = (text) =>
      [...document.querySelectorAll("button")].find(
        (b) => b.getClientRects().length && !b.disabled && b.textContent.trim() === text,
      );
    const until = Date.now() + 4000;
    for (const text of ["실시간 자막", "자막 시작", "중지"]) {
      while (!button(text) && Date.now() < until) await new Promise((r) => setTimeout(r, 20));
      button(text)?.click();
    }
    while (!document.querySelector(".meeting-result") && Date.now() < until)
      await new Promise((r) => setTimeout(r, 20));
    if (!document.querySelector(".meeting-result")?.innerText.includes("자막 0줄") ||
        button("보관함에 저장") || window.captionCitationFixture.reports ||
        !button("다음 자막 준비")) return false;
    button("다음 자막 준비").click();
    while (document.querySelector(".meeting-result") && Date.now() < until)
      await new Promise((r) => setTimeout(r, 20));
    return !document.querySelector(".meeting-result") && !button("다음 자막 준비") &&
      window.captionCitationFixture.sessionCalls.starts === 1;
  });
  return empty ? report : { passed: false, message: "Empty meeting was saved or reported incorrectly." };
}
