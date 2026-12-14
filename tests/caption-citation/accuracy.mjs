async function verifyAccuracy(page, fixtureUrl) {
  await page.cdp("Emulation.setDeviceMetricsOverride", {
    width: 1020,
    height: 720,
    deviceScaleFactor: 1,
    mobile: false,
  });
  await page.goto(fixtureUrl + "?results&accuracy");
  return page.evaluate(async () => {
    const fixture = window.captionCitationFixture;
    const get = (s) => document.querySelector(s);
    const button = (text) =>
      [...document.querySelectorAll("button")].find(
        (b) => b.textContent.trim() === text && !b.disabled && b.getClientRects().length,
      );
    async function wait(check, label) {
      const deadline = Date.now() + 4000;
      while (!check()) {
        if (Date.now() > deadline) throw new Error(label + " · " + document.body.innerText.slice(-350));
        await new Promise((resolve) => setTimeout(resolve, 20));
      }
    }
    const click = async (text) => {
      await wait(() => button(text), text);
      button(text).click();
    };
    try {
      await click("실시간 자막");
      await wait(() => get(".live-settings summary"), "caption settings");
      get(".live-settings summary").click();
      const choose = (select, id) => {
        select.value = id;
        select.dispatchEvent(new Event("change", { bubbles: true }));
      };
      await wait(() => get("#session-glossary"), "one-meeting glossary");
      choose(get("#session-glossary"), "client");
      await click("자막 시작");
      await click("작은 자막 창");
      await wait(() => fixture.overlay.frame, "overlay");
      if (fixture.startOptions.glossaryText !== "에코랩 | Echo Labs") throw new Error("Temporary choice not applied");
      if (JSON.parse(localStorage.getItem("malimana.live-glossaries")).selected !== "work")
        throw new Error("Changed the default");
      const say = (
        n,
        input = "system",
        text = "금요일까지 점검표를 공유합니다.",
        translation = "We will share the checklist by Friday.",
      ) => fixture.addPair(n, text, translation, input);
      say(1);
      say(2, "microphone");
      const folded = () => get(".live-reader .folded-caption");
      await wait(
        () => folded()?.textContent.includes("발언 1") && fixture.overlay.frame?.caption?.sequence === 1,
        "echo folded",
      );
      folded().querySelector("button[data-expand]").click();
      await wait(() => !folded(), "expand");
      get(".fold-echo input").click();
      await wait(() => fixture.overlay.frame?.caption?.sequence === 2, "overlay show all");
      get(".fold-echo input").click();
      fixture.overlay.keys.onmessage("bookmark");
      await wait(() => !folded() && button("중요 발언 1"), "keep marked row");
      say(3, "microphone");
      say(4, "system", undefined, "A different translation.");
      await wait(() => get(".live-reader").innerText.includes("A different translation."), "distinct translation");
      if (folded()) throw new Error("Real repetition hidden.");
      say(5, "system", "비용은 $28입니다.", "The price is $28.");
      say(6, "microphone", "비용은 €28입니다.", "The price is $28.");
      await wait(() => get(".live-reader").innerText.includes("€28"), "currency visible");
      // WebKit can clamp the offset during a transient resize before the
      // final row measurement. No user input occurred in this sequence.
      const list = get(".live-reader .live-captions");
      await wait(
        () => list.scrollHeight - list.scrollTop - list.clientHeight < 3 && list.scrollTop > 110,
        "at bottom before reflow",
      );
      const initialHeight = list.clientHeight;
      const initialTop = list.scrollTop;
      const style = list.style.flex;
      list.style.flex = "0 0 " + (initialHeight + 106) + "px";
      if (list.clientHeight < initialHeight + 100) throw new Error("transient resize did not occur");
      list.style.flex = "0 0 " + (initialHeight + 1) + "px";
      // Replay the observed one-row adjustment even on engines that do not clamp here.
      list.scrollTop = initialTop - 106;
      for (let i = 0; i < 6; i++) await new Promise(requestAnimationFrame);
      await wait(
        () => list.scrollHeight - list.scrollTop - list.clientHeight < 3 && !get(".caption-return-latest"),
        "unprompted reflow stopped live following",
      );
      list.style.flex = style;
      await click("중지");
      await wait(() => get("#session-glossary")?.value === "@default", "one-time choice leaked");
      await click("보관함에 저장");
      await click("보관함에서 열기");
      await wait(() => get(".archive-reader")?.innerText.includes("전체 6줄"), "preserve all captions");
      const savedChoice = () => get(".refinement-panel select");
      await wait(() => savedChoice()?.value === "client" && !savedChoice().disabled, "persisted glossary");
      choose(savedChoice(), "work");
      await wait(() => savedChoice()?.value === "work" && !savedChoice().disabled, "change meeting choice");
      await click("목록으로");
      await wait(() => get(".library-ledger button"), "ledger");
      get(".library-ledger button").click();
      await wait(() => savedChoice()?.value === "work" && !savedChoice().disabled, "reopen choice");
      await click("자막 교정");
      await wait(() => get(".edit-workspace")?.innerText.includes("기본 회의"), "correction choice");
      await click("금액 대조 2");
      await wait(
        () =>
          document.querySelectorAll(".edit-open").length === 2 && get(".edit-detail").innerText.includes("음성 인식"),
        "money is a review prompt",
      );
      choose(get('[aria-label="교정 목록 필터"]'), "all");
      await wait(() => document.querySelectorAll(".edit-open").length === 6, "show all records");
      const enter = (node, value) => {
        const type = node instanceof HTMLInputElement ? HTMLInputElement : HTMLTextAreaElement;
        Object.getOwnPropertyDescriptor(type.prototype, "value").set.call(node, value);
        node.dispatchEvent(new Event("input", { bubbles: true }));
      };
      for (const n of [1, 2]) {
        await wait(() => get(".edit-open:not(:disabled)"), "edit lines");
        document.querySelectorAll(".edit-open")[n - 1].click();
        await wait(() => get(".edit-detail h3").innerText.includes("발언 " + n + " ·"), "open term source");
        enter(get(".edit-detail textarea"), "금요일까지 체크리스트를 공유합니다.");
        await click("교정 저장");
        await wait(
          () =>
            get(".edit-toolbar span")?.innerText.includes("교정본 " + n) && !get(".edit-detail textarea").disabled,
          "saved edit",
        );
        if (n === 1 && get(".term-suggestions")) throw new Error("single correction suggested");
      }
      await wait(() => get(".term-suggestions button")?.innerText.includes("체크리스트"), "repeated term");
      get(".term-suggestions button").click();
      await wait(() => get(".quick-term[open]"), "term preview dialog");
      const fields = document.querySelectorAll(".quick-term input");
      if (fields[0].value !== "점검표" || fields[1].value !== "체크리스트") throw new Error("missing term pair");
      enter(fields[2], "Checklist");
      await click("교정 미리보기");
      await click("용어 저장");
      await wait(() => !get(".quick-term") && !get(".term-suggestions"), "saved recommendation still shown");
      await click("닫기");
      await click("실시간 자막");
      await wait(
        () => get("#session-glossary")?.selectedOptions[0].textContent.includes("기본 회의"),
        "next default",
      );
      const settings = JSON.parse(localStorage.getItem("malimana.live-glossaries"));
      if (!settings.glossaries.find((item) => item.id === settings.selected).text.includes("Checklist"))
        throw new Error("next meeting missed term");
      return {
        passed: true,
        message:
          "Term suggestions, per-meeting glossary, cross-input folding, expanded view, marks, prices and untouched archive passed.",
      };
    } catch (e) {
      return { passed: false, message: String(e) };
    }
  });
}
