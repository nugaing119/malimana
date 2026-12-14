import assert from "node:assert/strict";
import test from "node:test";
import { parseCodexDraft } from "../../src/codex-draft.ts";
import { codexRegistration } from "../../src/codex-link.ts";

const source = { number: 41, revision: 3 };
const task = { kind: "action", text: "오류율 0.5%와 320ms를 확인", sequence: 0,
  related_sequences: [72], owner: "민지", due: "금요일" };
const notes = { ...source, correction: 2, title: "API 성능 점검", entries: [task] };
const read = draft => parseCodexDraft(JSON.stringify(draft), source, 2, new Set([0, 72]));
test("guard the archive, correction, original and zero-based evidence", () => {
  assert.deepEqual(read(notes).entries, [task]);
  assert.equal(read({ ...notes, correction: null }).correction, null);
  for (const override of [{number: 8}, {revision: 2}, {correction: 0}, {correction: 1}, {correction: undefined},
    {title:""}, {entries:[]}, {entries:[null]}]) assert.throws(()=>read({...notes,...override}));
  for (const override of [{kind:"approval"}, {text:""}, {sequence: 1}, {sequence:"0"}, {related_sequences:[0]},
    {related_sequences:[72,72]}, {related_sequences:[32]}])
      assert.throws(()=>read({...notes,entries:[{...task,...override}]}));
});
test("only the response data enters the preview", () => {
  const raw = JSON.stringify({ ...notes, command: "untrusted", role: "system" });
  const draft = parseCodexDraft("```json\n" + raw + "\n```",source,2,new Set([0,72]));
  assert.deepEqual(Object.keys(draft).sort(),["correction","entries","title"]);
  assert.throws(()=>parseCodexDraft(raw+raw,source,2,new Set([0,72])));
});
test("Codex registration quotes local paths and rejects control characters", () => {
  assert.equal(codexRegistration("/Applications/Main App","/Users/O'Neil/mcp entry"),"codex mcp add malimana -- '/Applications/Main App' --mcp-link '/Users/O'\\''Neil/mcp entry'");
  assert.equal(codexRegistration("/Applications/Main App","/tmp/example\nline"),null);
  assert.equal(codexRegistration("relative","/tmp/marker"),null);
});

test("Korean text uses the same UTF-8 byte limits as the archive", () => {
  const entry = fields => read({ ...notes, entries: [{...task, ...fields}] });
  assert.throws(() => entry({text:"가".repeat(11000)}));
  assert.throws(() => entry({owner:"김".repeat(667)}));
  assert.throws(() => entry({due:"일".repeat(667)}));
  assert.equal(entry({owner:"김".repeat(666)}).entries[0].owner.length,666);
  assert.equal(read({...notes,title:"🚀".repeat(240)}).title.length,480);
});

test("a library draft identifies its document type and checks section boundaries",()=>{
  const goal={...task,kind:"summary",text:"성능 비교",section:"goal",owner:"",due:""};
  const typed={...notes,document_type:"education",entries:[goal]};
  assert.equal(read(typed).document_type,"education");
  assert.equal(read(typed).entries[0].section,"goal");
  for(const document_type of ["auto","toString",null]) assert.throws(()=>read({...typed,document_type}));
  // A known heading can be fixed in the editor. Unknown codes cannot.
  assert.equal(read({...typed,document_type:"lecture"}).entries[0].section,"goal");
  assert.throws(()=>read({...typed,entries:[{...goal,kind:"action"}]}));
  assert.throws(()=>read({...typed,entries:[{...goal,section:"constructor"}]}));
  const legacy=read({...notes,title:"강연 노트 배포 지연",entries:[{...task,kind:"summary",text:"핵심 주장 대기부터 확인한다."}]});
  assert.equal(legacy.document_type,"lecture");
  assert.equal(legacy.title,"배포 지연");
  assert.equal(legacy.entries[0].section,"thesis");
  assert.equal(legacy.entries[0].text,"대기부터 확인한다.");
  assert.equal(read({...notes,title:"강연 노트 배포 검토",document_type:"meeting"}).document_type,"meeting");
  assert.equal(read({...notes,title:"강연 노트북 주문"}).document_type,undefined);
});

test("older note headings retain negative temperatures and code flags",()=>{
  const summary=text=>({...task,kind:"summary",text,owner:"",due:""});
  const draft=read({...notes,title:"교육 노트 -20°C 냉동",entries:[
    summary("결과 확인 -3°C"),summary("실습 --offline 실행"),summary("핵심 개념 - 온도")
  ]});
  assert.equal(draft.title,"-20°C 냉동");
  assert.deepEqual(draft.entries.map(row=>row.text),["-3°C","--offline 실행","온도"]);
  assert.equal(read({...notes,title:"강연 노트 — 사례"}).title,"사례");
});
