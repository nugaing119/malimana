async function verifyKorean(page, fixtureUrl) {
  await page.goto(fixtureUrl + "?korean&draft");
  const draftChecks=await page.evaluate(async()=>{
    const get=s=>document.querySelector(s);
    const editor=()=>get(".draft-editor");
    const items=()=>[...document.querySelectorAll(".note-entry")];
    const toggle=i=>items()[i].querySelector(".evidence-toggle");
    const button=name=>[...document.querySelectorAll("button")].find(b=>b.textContent.trim()===name && b.getClientRects().length && !b.disabled);
    const wait=async(check,label)=>{
      const end=Date.now()+4500;
      while(!check()){
        if(Date.now()>end)throw new Error("draft: "+label);
        await new Promise(r=>setTimeout(r,20));
      }
    };
    function type(el,value) {
      const proto=el instanceof HTMLInputElement?HTMLInputElement.prototype:HTMLTextAreaElement.prototype;
      Object.getOwnPropertyDescriptor(proto,"value").set.call(el,value);
      el.dispatchEvent(new Event("input",{bubbles:true}));
    }
    try{
      await wait(()=>button("보관함"),"library");button("보관함").click();
      await wait(()=>get("#library-item-41:not(:disabled)"),"record");
      if(!get("#library-item-41").innerText.includes("강연 노트 완료"))throw new Error("missing saved lecture status");
      get("#library-item-41").click();
      await wait(()=>button("강연 노트 편집"),"edit");button("강연 노트 편집").click();
      await wait(()=>items().length===3,"three entries");
      if(!toggle(0).textContent.includes("근거 9개")||!toggle(0).textContent.includes("#0")||get(".extra-evidence"))
        throw new Error("incorrect folded references");
      toggle(0).click();
      await wait(()=>items()[0].querySelectorAll(".extra-evidence").length===8,"all evidence");
      await wait(()=>items()[0].innerText.includes("작성 당시의 교정문"),"saved correction");
      if(items()[0].innerText.includes("문서 저장 이후의 교정문"))throw new Error("wrong revision");
      const main=items()[0].querySelector('.evidence-panel input');
      type(main,"2");
      await wait(()=>items()[0].querySelector('[role="alert"]'),"duplicate primary");
      toggle(0).click();
      await wait(()=>toggle(0).getAttribute("aria-expanded")==="false","fold error");
      if(!items()[0].querySelector('[role="alert"]')||button("새 버전 저장"))throw new Error("hidden validation error");
      toggle(0).click();
      await wait(()=>items()[0].querySelector('.evidence-panel input'),"reopen");
      type(items()[0].querySelector('.evidence-panel input'),"0");
      await wait(()=>button("새 버전 저장"),"valid zero");
      toggle(2).click();
      await wait(()=>items()[2].querySelector(".evidence-panel input"),"open optional reference");
      type(items()[2].querySelector(".evidence-panel input"),"1e");
      toggle(2).click();
      await wait(()=>items()[2].querySelector('[role="alert"]'),"incomplete number remains invalid");
      if(button("새 버전 저장")) throw new Error("invalid reference removal allowed");
      toggle(2).click();
      await wait(()=>items()[2].querySelector(".evidence-panel input")?.value==="1e","unfinished value retained");
      type(items()[2].querySelector(".evidence-panel input"),"12");
      toggle(2).click();
      await wait(()=>button("새 버전 저장"),"repaired number");
      type(items()[1].querySelector("textarea"),"본문 편집 유지");
      toggle(1).click();
      await wait(()=>items()[1].querySelector(".extra-evidence"),"open second");
      if(!items()[0].querySelector(".extra-evidence")||items()[2].querySelector(".primary-evidence"))throw new Error("other disclosure changed");
      items()[0].querySelector(".entry-heading button").click();
      await wait(()=>items().length===2,"delete first");
      if(toggle(0).getAttribute("aria-expanded")!=="true"||toggle(1).getAttribute("aria-expanded")!=="false"||
         items()[0].querySelector("textarea").value!=="본문 편집 유지") throw new Error("moved expansion or lost body");
      toggle(0).click();
      await wait(()=>!items()[0].querySelector(".extra-evidence"),"collapse");
      button("새 버전 저장").click();
      await wait(()=>!editor()&&get('[aria-label="강연 노트 버전"]')?.value==="2","save while folded");
      await wait(()=>button("강연 노트 편집"),"ready to edit again");
      button("강연 노트 편집").click();
      await wait(()=>items().length===2,"reopen saved");
      if(!toggle(0).textContent.includes("근거 2개")||items()[0].querySelector("textarea").value!=="본문 편집 유지")
        throw new Error("lost references or body after reopen");
      toggle(0).click();
      await wait(()=>items()[0].querySelector(".extra-evidence"),"toggle only");
      await wait(()=>items()[0].innerText.includes("작성 당시의 교정문"),"saved secondary evidence");
      if(items()[0].innerText.includes("문서 저장 이후의 교정문")) throw new Error("newer correction replaced original link");
      get(".library-dialog[open] header button").click();
      await wait(()=>!editor(),"toggle marked editor dirty");
      await wait(()=>button("강연 노트 편집"),"ready to edit again");
      button("강연 노트 편집").click();
      await wait(()=>items().length===2,"keyboard check");
      return {passed:true};
    }catch(e){return {passed:false,message:e.stack || String(e)};}
  });
  if(!draftChecks.passed)return draftChecks;
  const firstToggle='.note-entry[aria-label="항목 1"] .evidence-toggle';
  await page.focus(firstToggle);
  await page.keyboard.press("Enter");
  await page.waitForFunction(s=>document.querySelector(s)?.getAttribute("aria-expanded")==="true",firstToggle,{timeout:3500});
  await page.keyboard.press("Space");
  await page.waitForFunction(s=>document.activeElement===document.querySelector(s)&&document.querySelector(s)?.getAttribute("aria-expanded")==="false",firstToggle,{timeout:3500});
  await page.goto(fixtureUrl + "?korean&pairs");
  const comparisons=await page.evaluate(async()=>{
    const el=s=>document.querySelector(s);
    async function wait(check,label){
      const end=Date.now()+3800;
      while(!check()){ if(Date.now()>end) throw new Error("comparison: "+label);
        await new Promise(r=>setTimeout(r,20)); }
    }
    async function click(label){
      const find=()=>[...document.querySelectorAll("button")].find(b=>b.textContent.trim()===label && b.getClientRects().length && !b.disabled);
      await wait(find,label);find().click();
    }
    const field=()=>el(".technical-review textarea");
    const peer=n=>el('[aria-label="대조 발언 #'+n+' 열기"]');
    try {
      await click("보관함");
      await wait(()=>el("#library-item-41:not(:disabled)"),"load");el("#library-item-41").click();
      await click("자막 검수");await click("표기 대조 2");
      await wait(()=>peer(15)&&field()?.value==="윈호는 열 건입니다.","first line untouched");
      const card=el(".review-pairs").innerText;
      if(!card.includes("민호는 0건입니다.")||!card.includes("00:01:03"))throw new Error("no corrected peer or time");
      peer(15).focus();
      peer(15).click();
      await wait(()=>document.activeElement===el(".technical-review h3"),"focus followed peer");
      await wait(()=>peer(0)&&field().value==="민호는 0건입니다.","jump by sequence");
      await click("확인 완료");
      await wait(()=>el(".technical-review h3").innerText.includes("확인 완료"),"checked");
      el(".review-options input").click();
      await wait(()=>peer(15)&&field()?.value.includes("윈호"),"unconfirmed only");
      peer(15).click();
      await wait(()=>peer(0)&&!el(".review-options input").checked,"open checked peer");
      peer(0).click();
      await wait(()=>peer(15)&&field()?.value.includes("윈호"),"return to caption zero");
      Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype,"value").set.call(field(),"민호는 0건입니다.");
      field().dispatchEvent(new Event("input",{bubbles:true}));
      await wait(()=>peer(15)?.disabled,"protect unsaved edit");
      await click("교정 저장");
      await wait(()=>el(".technical-review")?.innerText.includes("교정본 1") &&
        el(".review-original") && !el(".review-pairs"),"no stale conflict after review reload");
      if(!el(".review-original").innerText.includes("윈호는 열 건")||!el(".review-original").innerText.includes("민호는 0건"))throw new Error("original lost");
      return {passed:true};
    }catch(e){return {passed:false,message:e.stack || String(e)};}
  });
  if(!comparisons.passed)return comparisons;
  await page.goto(fixtureUrl + "?korean");
  const correction = await page.evaluate(async () => {
    const fixture = window.captionCitationFixture;
    const dialog = () => document.querySelector(".library-dialog[open]");
    async function wait(check, label) {
      const deadline = Date.now() + 4500;
      while (!check()) {
        if (Date.now() > deadline) throw new Error(label + " · " + document.body.innerText.slice(-400));
        await new Promise((resolve) => setTimeout(resolve, 20));
      }
    }
    async function click(name) {
      const button = () => [...document.querySelectorAll("button")].find(
        (el) => el.textContent.trim() === name && !el.disabled && el.getClientRects().length,
      );
      await wait(button, name);
      button().click();
    }
    try {
      await click("실시간 자막");
      await wait(()=>document.querySelector(".live-settings summary"),"settings");
      document.querySelector(".live-settings summary").click();
      await wait(()=>document.querySelector(".advanced-options summary"),"advanced");
      document.querySelector(".advanced-options summary").click();
      const before=localStorage.getItem("malimana.live-glossaries");
      await click("기술 용어집 추가");
      await wait(()=>document.querySelector(".live-glossary-dialog textarea")?.value.includes("DGX Spark"),"preview preset");
      if(localStorage.getItem("malimana.live-glossaries")!==before) throw new Error("preview modified settings");
      document.querySelector(".live-glossary-dialog button[type=submit]").click();
      await wait(()=>document.querySelector("#live-glossary")?.selectedOptions[0]?.textContent.startsWith("AI와 개발"),"saved preset");
      const now=JSON.parse(localStorage.getItem("malimana.live-glossaries"));
      const hints=()=>document.querySelector(".hint-mode input");
      await wait(()=>hints(),"technical options");
      if(hints().checked || now.glossaries.find(g=>g.id===now.selected).whisperHints!==false)
        throw new Error("Technical glossary biased the decoder by default");
      hints().click();
      await wait(()=>hints().checked,"manual hint opt-in");
      const saved=JSON.parse(localStorage.getItem("malimana.live-glossaries"));
      if(!saved.glossaries.find(g=>g.id===saved.selected).whisperHints)throw new Error("Lost per-glossary choice");
      hints().click();
      await wait(()=>!hints().checked,"restore post-recognition only");
      if(now.glossaries.length!==(before?JSON.parse(before).glossaries.length:0)+1) throw new Error("overwritten preset");
      const topic = document.querySelector("#glossary-topic");
      topic.value="identity";topic.dispatchEvent(new Event("change",{bubbles:true}));
      await click("기술 용어집 추가");
      await wait(()=>document.querySelector(".live-glossary-dialog textarea")?.value.includes("Keycloak"),"identity preset");
      if(document.querySelector(".preset-scope select")?.value!=="once") throw new Error("Preset changed default");
      document.querySelector(".live-glossary-dialog button[type=submit]").click();
      await wait(()=>document.querySelector("#session-glossary")?.selectedOptions[0]?.textContent.includes("클라우드·인증"),"meeting-only preset");
      if(document.querySelector("#live-glossary").value!==now.selected) throw new Error("Changed default glossary");
      await click("보관함");
      await wait(() => document.querySelector("#library-item-41:not(:disabled)"), "Korean recording");
      if(!document.querySelector("#library-item-41").innerText.includes("자막만 저장"))throw new Error("missing caption status");
      document.querySelector("#library-item-41").click();
      await click("자막 검수");
      await wait(() => dialog()?.querySelector(".review-row"), "review without saved minutes");
      if (dialog().innerText.includes("회의록") || dialog().innerText.includes("문맥 확인")) throw new Error("Unexpected notes in caption review");
      dialog().querySelector("header button").click();
      await click("자막 교정");
      await wait(() => dialog()?.querySelector("textarea:not(:disabled)"), "caption loaded");
      if (dialog().querySelector(".edit-line input[type=checkbox], option[value=picked]") ||
          [...dialog().querySelectorAll("button")].some(el=>el.textContent.includes("재번역")))
        throw new Error("Korean-only editor offers translation");
      const area = dialog().querySelector("textarea");
      Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value").set.call(area, "이전 연결 지연은 15ms였습니다.");
      area.dispatchEvent(new Event("input", { bubbles: true }));
      await click("교정 저장");
      await wait(() => dialog()?.innerText.includes("교정을 저장했습니다."), "correction saved");
      await click("수정 이력");
      await wait(() => dialog().querySelector(".edit-history button"), "history");
      if (/재번역 필요|재번역 전|번역 누락|번역 실패/.test(dialog().innerText)) throw new Error("Unexpected translation warning");
      dialog().querySelector("header button").click();
      await wait(() => !dialog(), "edition");
      await click("문서 내보내기");
      await wait(() => dialog()?.querySelector('option[value="corrected"]'), "export version");
      const boxes = dialog().querySelectorAll("input[type=checkbox]");
      if (!boxes[0].checked || boxes[1].checked) throw new Error("Expected only the original transcript by default");
      const select = dialog().querySelector('option[value="corrected"]').closest("select");
      select.value = "corrected";
      select.dispatchEvent(new Event("change", { bubbles: true }));
      await new Promise(requestAnimationFrame);
      if (dialog().innerText.includes("재번역 전")) throw new Error("Unexpected export warning");
      const name=()=>dialog().querySelector('input[aria-label="파일 이름"]');
      await wait(()=>name()?.value.endsWith("_자막교정_s01_c01"),"caption version filename");
      function rename(value) {
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,"value").set.call(name(),value);
        name().dispatchEvent(new Event("input",{bubbles:true}));
      }
      rename("../경로");
      await wait(()=>dialog().querySelector('[role="alert"]'),"reject path");
      rename("기술회의_교정본");
      await click("파일 저장");
      await wait(() => fixture.exportsRequested.length, "export");
      await wait(()=>dialog()?.innerText.includes("기술회의_교정본_사본2.docx"),"show actual copy name");
      if(fixture.exportsRequested[0].fileStem!=="기술회의_교정본")throw new Error("Edited name not applied");
      const opts = fixture.exportsRequested[0];
      if (!opts.original || opts.translation || opts.correction !== 1 || fixture.errors.length) {
        throw new Error(JSON.stringify([opts, fixture.errors]));
      }
      return { passed: true, message: "Korean-only correction, history and original-only export passed." };
    } catch (error) {
      return { passed: false, message: error.stack || String(error) };
    }
  });
  if (!correction.passed) return correction;
  await page.goto(fixtureUrl + "?korean&outline");
  const outline = await page.evaluate(async () => {
    const get = (s) => document.querySelector(s);
    const wait = async (fn, name) => {
      const until = Date.now() + 4000;
      while (!fn()) {
        if (Date.now() > until) throw new Error(name+" · "+document.body.innerText.slice(-340));
        await new Promise(resolve=>setTimeout(resolve,20));
      }
    };
    try {
      const tab=()=>[...document.querySelectorAll(".work-tab")].find(b=>b.textContent.trim()==="보관함");
      await wait(tab,"library");tab().click();
      await wait(()=>get("#library-item-41:not(:disabled)"),"archive");
      get("#library-item-41").click();
      await wait(()=>get(".library-notes summary"),"note");
      get(".library-notes summary").click();
      await wait(()=>document.querySelectorAll(".note-brief button").length===3,"three highlights");
      const panel=get(".library-notes");
      const text=panel.innerText;
      if (!text.includes("할 일 · 민지") || text.lastIndexOf("복구 시험")>text.lastIndexOf("미결 사항")
          || panel.scrollWidth>panel.clientWidth+1 || panel.querySelectorAll(".evidence").length!==5)
        throw new Error("owner group, citations or overflow: "+text);
      panel.querySelectorAll(".note-brief button")[2].click();
      await wait(()=>get(".archive-reader .caption-search-status")?.textContent.includes("발언 순번 9"),"highlight jump");
      return {passed:true,message:"Korean corrections, original-only export, grouped notes and evidence jump passed."};
    } catch (e) {return {passed:false,message:e.stack || String(e)};}
  });
  if(!outline.passed) return outline;
  await page.goto(fixtureUrl + "?korean&verify");
  return page.evaluate(async()=>{
    const get = s=>document.querySelector(s);
    const dialog=()=>get(".library-dialog[open]");
    const until=async(check, label)=>{
      const end=Date.now()+4500;
      while(!check()){
        if(Date.now()>end) throw new Error(label+" · "+(dialog()??document.body).innerText.slice(-350));
        await new Promise(r=>setTimeout(r,20));
      }
    };
    const click=async name=>{
      const button=()=>[...document.querySelectorAll("button")].find(b=>!b.disabled&&b.getClientRects().length&&b.textContent.trim()===name);
      await until(button,name);button().click();
    };
    try {
      await click("보관함");
      await until(()=>get("#library-item-41:not(:disabled)"),"record");
      get("#library-item-41").click();
      await click("회의록 검수");
      await until(()=>dialog()?.querySelectorAll(".review-row").length===3,"context only");
      if(!dialog().querySelector(".review-note")?.innerText.includes("문장이 여기서 끊기기도"))throw new Error("version evidence");
      await click("수치 확인 1");
      await until(()=>dialog()?.querySelector(".review-warning")?.innerText.includes("버전 표기"),"numerical review reason");
      if (!dialog().innerText.includes("3.1") || !dialog().innerText.includes("3.7"))throw new Error("lost quantity");
      await click("문맥 확인 3");
      await click("확인 완료");
      await until(()=>dialog().innerText.includes("확인 취소"),"mark");
      await click("다음 발언");
      await until(()=>dialog().innerText.includes("3.7")&&dialog().querySelector("textarea")?.value.includes("QN"),"unknown name");
      if(dialog().querySelector("textarea").value.includes("Qwen"))throw new Error("guessed a model");
      await click("다음 발언");
      await until(()=>dialog().querySelector("textarea")?.value==="DGX Spark나 이런 거는","candidate");
      if(!dialog().innerText.includes("DJX파크") || !dialog().innerText.includes("두 대로 점검합니다.")) throw new Error("missing original/context");
      await click("교정 저장");
      await until(()=>dialog().innerText.includes("교정본 1"),"saved");
      await click("확인 완료");
      await until(()=>dialog().innerText.includes("확인 취소"),"marked after edit");
      if(dialog().innerText.includes("다시 생성"))throw new Error("regeneration still available");
      dialog().querySelector("header button").click();
      await until(()=>get('[aria-label="회의록 버전"]')?.value==="2","new version");
      await click("버전 비교");
      await until(()=>dialog()?.innerText.includes("DJX파크")&&dialog().innerText.includes("DGX Spark"),"compare versions");
      if(!dialog().innerText.includes("변경 1")||dialog().scrollWidth>dialog().clientWidth+1) throw new Error("wrong count or clipped diff");
      dialog().querySelector("header button").click();
      await click("회의록 검수");
      await until(()=>dialog()?.querySelectorAll(".review-row").length===3,"saved overview remains intact");
      await click("전체 발언 5");
      await until(()=>dialog()?.querySelectorAll(".review-row").length===5,"show all including prior marks");
      const marked=[...dialog().querySelectorAll(".review-row")].filter(b=>b.textContent.includes("✓"));
      if(marked.length!==2 || !marked.some(b=>b.textContent.includes("#71")))throw new Error("stale review marks");
      marked.find(b=>b.textContent.includes("#71")).click();
      await until(()=>dialog()?.innerText.includes("확인 취소"),"persisted");
      dialog().querySelector("header button").click();
      const fixture=window.captionCitationFixture;
      await click("MCP로 공유");
      await until(()=>get('[aria-label="공유할 자막"]'),"approval form");
      const scopeText = dialog().innerText;
      if (!scopeText.includes("전체 자막") || !scopeText.includes("공유 시작") ||
          /외부 전송|OpenAI|회수할 수/.test(scopeText)) throw new Error("unexpected MCP approval copy");
      const choice=get('[aria-label="공유할 자막"]');
      if(choice.value!=="0"||fixture.selection||dialog().querySelector("input:checked"))throw new Error("additional data shared without approval");
      choice.value="1";choice.dispatchEvent(new Event("change",{bubbles:true}));
      dialog().querySelector('[aria-label="중요 표시 포함"]').click();
      await click("공유 시작");
      await until(()=>fixture.selection?.options?.correction===1,"corrected choice");
      const opts=fixture.selection.options;
      if(!opts.bookmarks||opts.speaker_version||opts.glossary)throw new Error("wrong optional fields");
      await until(()=>get("#library-agent-sharing")?.innerText.includes("교정본 1"),"shared status");
      const chooseType=(el,v)=>{el.value=v;el.dispatchEvent(new Event("change",{bubbles:true}));};
      await until(()=>get('[aria-label="요청 문서 유형"]'),"load document request");
      const request=get('[aria-label="요청 문서 유형"]');
      if (request?.value!=="auto") throw new Error("missing automatic document request");
      await click("문서 요청 복사");
      await until(()=>fixture.clipboard.at(-1)?.includes("list_shared_library"),"agent handoff");
      const prompt=fixture.clipboard.at(-1);
      if(!prompt.includes("$malimana 자동")) throw new Error("auto detection missing");
      chooseType(request,"education");
      await until(()=>request.value==="education","education request");
      if(!prompt.includes("#0041, 버전 1, 발언 순번") || !prompt.includes("교정본 1 · 종료 HH:MM:SS"))
        throw new Error("no pasteable citation");
      if(!prompt.includes("교정본 1") || !prompt.includes("after_sequence") || !prompt.includes("view_id") ||
        prompt.includes("TEST") || prompt.includes("320ms"))throw new Error("wrong handoff content");
      await click("보관함용 요청 복사");
      await until(()=>fixture.clipboard.at(-1)?.includes('"correction":1'),"structured request");
      const format=fixture.clipboard.at(-1);
      if(![prompt,format].every(p=>p.includes("발언자")&&p.includes("미정")))throw new Error("unconfirmed owner guidance missing");
      if(!format.includes("$malimana 교육")||!format.includes("document_type")||!format.includes("goal"))
        throw new Error("wrong requested template");
      if(!prompt.includes("담당자 미정") || ![prompt,format].every(p=>p.startsWith("$malimana ")) ||
         !format.includes("실습") || !format.includes("action") || format.includes("320ms"))
        throw new Error("missing minutes workflow or unexpected transcript example");
      if(!format.includes('"number":41') || !format.includes('"revision":1') || format.includes("TEST"))throw new Error("wrong source");
      if(fixture.draftTicket)throw new Error("read grant started a draft");
      await click("문서 작성 요청");
      await until(()=>fixture.draftTicket?.document_type==="education","selected request mode");
      await click("요청 취소");
      await until(()=>!fixture.draftTicket,"cancel awaiting");
      await click("문서 작성 요청");
      await until(()=>fixture.draftTicket?.document_type==="education","new request");
      fixture.delivered={request_id:"one",number:41,revision:1,view_id:"fixture",correction:1,document_type:"education",
        title:"기술 교육",entries:[{kind:"summary",section:"goal",text:"자동으로 전달한 자료",sequence:71,related_sequences:[74]}]};
      await click("목록으로");
      const record=()=>get("#library-item-41:not(:disabled)");
      await until(()=>record()?.innerText.includes("작성 대기"),"waiting in library");
      if(!record().innerText.includes("회의록 완료")||!record().innerText.includes("2판"))throw new Error("existing saved note lost");
      fixture.agentAccess.share_unavailable=true;
      await until(()=>record()?.innerText.includes("초안 확인 실패"),"failed status can be retried");
      if(!record().innerText.includes("회의록 완료"))throw new Error("lost saved status on failure");
      fixture.agentAccess.share_unavailable=false;
      const retryStatus=[...document.querySelectorAll("button")].find(b=>b.textContent.trim()==="다시 확인" && b.getClientRects().length);
      retryStatus.focus();
      await click("다시 확인");
      await until(()=>record()?.innerText.includes("작성 대기"),"waiting restored after retry");
      if(document.activeElement!==record())throw new Error("retry lost keyboard focus");
      fixture.draftTicket.ready=true;
      await until(()=>record()?.innerText.includes("초안 도착"),"receipt while viewing list");
      if(record().innerText.includes("작성 대기")||!record().innerText.includes("회의록 완료")||
         record().innerText.includes("교육 노트 완료"))throw new Error("unreviewed draft marked saved");
      record().click();
      await until(()=>Array.from(document.querySelectorAll("button")).some(b=>b.textContent.trim()==="받은 초안 폐기"),"delivery arrived");
      const discard=Array.from(document.querySelectorAll("button")).find(b=>b.textContent.trim()==="받은 초안 폐기");
      discard.focus();
      await click("받은 초안 폐기");
      await until(()=>document.activeElement===discard && discard.textContent.trim()==="초안 유지","focus stays on keep");
      await click("초안 유지");
      await until(()=>document.activeElement===discard && discard.textContent.trim()==="받은 초안 폐기","focus stays on discard");
      await click("받은 초안 검수");
      await until(()=>dialog()?.querySelector(".note-entry textarea")?.value==="자동으로 전달한 자료","read draft directly");
      if(!dialog().innerText.includes("초안 요청 후 문서가 변경됐습니다") || get('[aria-label="회의록 버전"]').value!=="2" || !dialog().innerText.includes("교정본 1") ||
        dialog().querySelector('[aria-label="문서 유형"]').value!=="education"||fixture.clipboard.at(-1)!==format)
        throw new Error("changed saved document, clipboard, or source");
      dialog().querySelector("header button").click();
      await until(()=>!dialog(),"close preview");
      await click("받은 초안 검수");
      await until(()=>dialog()?.querySelector(".note-entry"),"reopen unsaved draft");
      await click("새 버전 저장");
      await until(()=>!dialog()&&!fixture.draftTicket&&get('[aria-label="교육 노트 버전"]')?.value==="3","explicit save once");
      await click("목록으로");
      await until(()=>record()?.innerText.includes("교육 노트 완료")&&record().innerText.includes("3판"),"saved education in list");
      if(/초안 도착|작성 대기|회의록 완료/.test(record().innerText))throw new Error("stale delivery after save");
      record().click();
      await click("MCP 공유 해제");
      await until(()=>fixture.selection===null,"revoked");
      await click("MCP로 공유");
      await until(()=>get('[aria-label="공유할 자막"]'),"clean approval");
      if (get('[aria-label="공유할 자막"]').value!=="0" ||dialog().querySelector("input:checked"))throw new Error("new approval inherited sensitive choices");
      dialog().querySelector("header button").click();
      await click("Codex 초안 가져오기");
      await until(()=>dialog()?.querySelector("textarea"),"draft form");
      const area=dialog().querySelector("textarea");
      const enter=(data)=>{
        Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype,"value").set.call(area,JSON.stringify(data));
        area.dispatchEvent(new Event("input",{bubbles:true}));
      };
      const note={number:41,revision:1,correction:1,title:"AI 인프라 점검",entries:[{kind:"decision",text:"DGX Spark 두 대 점검",sequence:71,related_sequences:[74]}]};
      enter({...note,number:42});
      await click("근거 확인");
      await until(()=>dialog().querySelector('[role=alert]'),"reject wrong source");
      enter({...note,document_type:"meeting",entries:[{...note.entries[0],kind:"summary",section:"goal"}]});
      await click("근거 확인");
      await until(()=>dialog()?.querySelector(".note-entry"),"preview");
      const first=()=>dialog().querySelector(".note-entry");
      const toggle=()=>first().querySelector(".evidence-toggle");
      if(!toggle() || toggle().getAttribute("aria-expanded")!=="false" || first().innerText.includes("DJX파크"))
        throw new Error("Evidence must start collapsed");
      const text=first().querySelector("textarea");
      if(!text.value.includes("DGX Spark") || text.getBoundingClientRect().bottom>dialog().querySelector("footer").getBoundingClientRect().top+1 ||
         !(text.compareDocumentPosition(toggle()) & Node.DOCUMENT_POSITION_FOLLOWING)) throw new Error("First draft body hidden");
      if(!toggle().textContent.includes("근거 2개") || !toggle().textContent.includes("#71") || !toggle().textContent.includes("00:01:11"))
        throw new Error("Collapsed source identity missing");
      toggle().click();
      await until(()=>first().innerText.includes("DJX파크")&&first().innerText.includes("두 대로 점검합니다."),"preview sources");
      if(!first().innerText.includes("DGX Spark나 이런 거는") ||
          first().innerText.indexOf("DJX파크")>first().innerText.indexOf("두 대로 점검합니다."))throw new Error("primary and correction order");
      toggle().click();
      await until(()=>toggle().getAttribute("aria-expanded")==="false","collapse");
      if(!dialog().innerText.includes("새 유형에 없는 소제목"))throw new Error("no incompatible heading warning");
      if(!dialog().innerText.includes("교정본 1")||get('[aria-label="교육 노트 버전"]').value!=="3") throw new Error("saved prematurely");
      await click("새 버전 저장");
      await until(()=>!dialog()&&get('[aria-label="회의록 버전"]')?.value==="4","new version");
      await click("회의록 편집");
      const typeField=()=>dialog()?.querySelector('[aria-label="문서 유형"]');
      await until(()=>typeField()?.value==="meeting","old format is meeting");
      chooseType(typeField(),"education");
      await until(()=>dialog().innerText.includes("교육 노트 편집"),"education edit");
      chooseType(dialog().querySelector(".note-entry select"),"goal");
      await click("새 버전 저장");
      await until(()=>!dialog()&&get('[aria-label="교육 노트 버전"]')?.value==="5","saved training");
      await click("교육 노트 편집");
      await until(()=>typeField()?.value==="education","education kept");
      if(dialog().querySelector(".note-entry select").value!=="goal") throw new Error("lost goal");
      chooseType(typeField(),"lecture");
      await until(()=>dialog().innerText.includes("강연 노트 편집"),"lecture edit");
      chooseType(dialog().querySelector(".note-entry select"),"thesis");
      await click("새 버전 저장");
      await until(()=>!dialog()&&get('[aria-label="강연 노트 버전"]')?.value==="6","saved talk");
      await click("문서 내보내기");
      const name=()=>dialog()?.querySelector('[aria-label="파일 이름"]')?.value;
      await until(()=>name()?.endsWith("_강연노트_v06"),"talk filename");
      chooseType(dialog().querySelector('[aria-label="내보낼 문서"]'),"5");
      await until(()=>name()?.endsWith("_교육노트_v05"),"earlier training filename");
      const chart=()=>dialog()?.querySelector('[aria-label="비교 가능한 수치에 그래프 추가"]');
      if(!chart()?.checked)throw new Error("missing graph default");
      const formatSelect=dialog().querySelector("select");
      chooseType(formatSelect,"pdf");
      await until(()=>formatSelect.value==="pdf" && chart()?.checked,"pdf graph default");
      chart().click();
      chooseType(formatSelect,"md");
      await until(()=>!chart(),"graph hidden in markdown");
      chooseType(formatSelect,"docx");
      await until(()=>chart() && !chart().checked,"retain selection");
      await click("파일 저장");
      await until(()=>fixture.exportsRequested.at(-1)?.includeCharts===false,"no chart on export");
      dialog().querySelector("header button").click();
      await click("에이전트 연결 설정");
      await click("MCP 끄기");
      await click("Codex 재연결 켜기");
      const mcpSection = [...document.querySelectorAll(".settings-connection")].find(el => el.querySelector("h3")?.textContent === "로컬 MCP");
      if (!mcpSection?.innerText.includes("Codex") || /외부 전송|OpenAI|전송될 수/.test(mcpSection.innerText))
        throw new Error("unexpected Codex settings copy");
      await click("Codex 등록 명령 복사");
      await until(()=>fixture.clipboard.at(-1)?.startsWith("codex mcp add malimana"),"registration");
      const cli=fixture.clipboard.at(-1);
      if(!cli.includes("--mcp-link")||cli.includes("SECRET")||cli.includes("session-only")||fixture.agentAccess.shared_library) throw new Error("registration leaked a key or a grant");
      await click("설정");
      await click("MCP로 공유");
      await click("공유 시작");
      await until(()=>fixture.selection?.number===41,"temporary grant");
      await click("에이전트 연결 설정");
      await until(()=>get(".settings-connection .credentials")?.innerText.includes("공유 중"),"active grant");
      fixture.failDisconnect=true;
      await click("재연결 해제");
      await until(()=>get("#settings-connections")?.innerText.includes("공유만 해제된 시험 오류") &&
        !get("#settings-connections")?.innerText.includes("공유 중"),"refresh after partial failure");
      await click("재연결 해제");
      await until(()=>!fixture.agentAccess,"forget");
      return {passed:true,message:"Korean review, approval, local draft import and Codex reconnect config passed."};
    } catch(e) {return {passed:false,message:e.stack || String(e)};}
  });
}
