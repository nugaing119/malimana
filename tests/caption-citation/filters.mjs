async function verifyFilters(page, fixtureUrl) {
  await page.goto(fixtureUrl+"?korean&filters");
  return page.evaluate(async()=>{
    const get=s=>document.querySelector(s);
    const f=window.captionCitationFixture;
    async function wait(check,label){
      const end=Date.now()+5000;
      while(!check()){
        if(Date.now()>end)throw new Error(label+" · "+document.body.innerText.slice(-240));
        await new Promise(resolve=>setTimeout(resolve,30));
      }
    }
    const field=name=>get('select[aria-label="'+name+'"]');
    const select=(name,value)=>{
      const el=field(name); el.value=value;
      if(el.value!==value)throw new Error("Missing choice "+value);
      el.dispatchEvent(new Event("change",{bubbles:true}));
    };
    const click=async name=>{
      const button=()=>Array.from(document.querySelectorAll("button")).find(b=>!b.disabled&&b.getClientRects().length&&b.innerText.trim()===name);
      await wait(button,name);button().click();
    };
    const record=()=>get("#library-item-41:not(:disabled)");
    const searchCaptions=async()=>{
      select("보관함 검색 범위","captions");
      const input=get('[aria-label="보관함 자막 본문"]');
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,"value").set.call(input,"지연");
      input.dispatchEvent(new Event("input",{bubbles:true}));
      await click("찾기");
    };
    const empty=()=>!record()&&get(".workspace-empty")?.innerText.includes("검색 결과");
    try {
      await click("보관함");
      await wait(()=>record() && field("문서 상태") && field("문서 유형"),"library filters");
      select("문서 상태","waiting");
      await wait(()=>record()?.innerText.includes("작성 대기") && f.lastFilter?.document_status==="waiting","pending");
      select("문서 유형","lecture");
      await wait(empty,"other type");
      select("문서 유형","education");
      await wait(record,"requested type");
      select("문서 상태","arrived");
      await wait(empty,"empty before arrival");
      f.agentAccess.share_unavailable=true;
      await wait(()=>get(".library-workspace [role=alert] button"),"retry when filtered out");
      f.agentAccess.share_unavailable=false;
      const retry=get(".library-workspace [role=alert] button");
      retry.focus();
      retry.click();
      await wait(()=>document.activeElement===get("#library-query input[type=search]"),"retry focus fallback");
      f.draftTicket.ready=true;
      await wait(()=>record()?.innerText.includes("초안 도착"),"arrived while hidden by filter");
      select("문서 상태","completed");
      await wait(empty,"draft is not complete");
      select("문서 유형","meeting");
      await wait(record,"previously saved meeting");
      record().click();
      await click("목록으로");
      await wait(record,"return from detail");
      if(field("문서 상태").value!=="completed" || field("문서 유형").value!=="meeting")throw new Error("lost filters");
      await searchCaptions();
      await wait(()=>get(".library-caption-excerpt")?.innerText.includes("지연"),"caption with document filters");
      select("문서 상태","captions");
      await wait(()=>get(".workspace-empty")?.innerText.includes("일치하는 자막"),"no caption-only hit");
      if (!field("문서 유형").disabled || field("문서 유형").value!=="")throw new Error("incompatible type");
      await click("필터 초기화");
      await wait(()=>record()&&field("보관함 검색 범위").value==="records","reset");
      if(field("문서 상태").value || field("문서 유형").value || !record().innerText.includes("회의록 완료"))throw new Error("reset status");
      await click("홈");
      f.draftTicket={request_id:"second",document_type:"education",ready:false,base:1};
      f.paging=true;
      await click("보관함");
      await wait(record,"returned for next request");
      select("문서 상태","waiting");
      await wait(()=>record()?.innerText.includes("작성 대기"),"new request");
      await searchCaptions();
      await wait(()=>get(".library-caption-excerpt"),"first page");
      await click("더 보기");
      await wait(()=>f.releasePage,"delayed page");
      f.draftTicket.ready=true;
      await wait(()=>get(".workspace-empty")?.innerText.includes("일치하는 자막"),"stale page after delivery");
      f.releasePage();
      await wait(()=>f.pageDone,"late response");
      if(get(".library-caption-excerpt"))throw new Error("stale page appended");
      return {passed:true,message:"Document filters, draft arrival, caption search and reset passed."};
    }catch(e){return {passed:false,message:String(e)};}
  });
}
