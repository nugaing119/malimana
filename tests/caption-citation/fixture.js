const filterTrial = new URLSearchParams(location.search).has("filters");
const koreanTrial = new URLSearchParams(location.search).has("korean");
const pairTrial = new URLSearchParams(location.search).has("pairs");
const accuracyTrial = new URLSearchParams(location.search).has("accuracy");
const legacyAuto = new URLSearchParams(location.search).has("legacy");
const resultTrial = new URLSearchParams(location.search).has("results");
const trialDirection = resultTrial && !accuracyTrial ? "en-ko" : "ko-en";
if (resultTrial) {
  localStorage.setItem("malimana.caption-setup-dismissed","1");
  localStorage.setItem("malimana.live-caption-options",JSON.stringify({source:"both",direction:trialDirection,engine:"whisper_turbo_q5",glossaryHints:true}));
  localStorage.setItem("malimana.live-whisper-translator","apple");
  localStorage.setItem("malimana.meeting-preferences",JSON.stringify({autoSave:false,minutes:legacyAuto?"auto":"manual"}));
}
let recordGlossary=null;
if(accuracyTrial) localStorage.setItem("malimana.live-glossaries",JSON.stringify({
  selected:"work",glossaries:[
    {id:"work",name:"기본 회의",text:"기획팀 | Planning Team"},
    {id:"client",name:"고객사 회의",text:"에코랩 | Echo Labs"}
  ]}));
const meetingTrial = new URLSearchParams(location.search).has("meeting");
let startOptions;
let trashed;
let labels={folder:"",tags:[],favorite:false};
let roster={version:0,people:[],assignments:{}};
const versions=[];
function addVersion(body,refinement=null) {
  const version={edition:versions.length+1,body,refinement,origin:"mock",created_at:createdAt,missed:1,unverified:[{first:"4",last:"7",pass:"records",reason:"근거 검증 실패"}]};
  versions.unshift(version);
  return version;
}
const editions=[];
const editLog=[];
const latestEdits=new Map();
const checkedLines = new Set();
function pushEdit(sequence,text,translation){
 const row={sequence,version:editLog.length+1,text,translation,warning:null,origin:"시험",created_at:createdAt};
 editLog.unshift(row);
 if(text||translation)latestEdits.set(sequence,row);else latestEdits.delete(sequence);
 return row;
}
const firstRun = new URLSearchParams(location.search).has("setup");
const longSession = new URLSearchParams(location.search).has("long");
const liveId = "caption-citation-fixture";
const createdAt = 1796820780000;
const captions = [
  ...Array.from({ length: 28 }, (_, index) => ({
    sequence: index + 1,
    input: "system",
    end_ms: (index + 1) * 3000,
    original: `기술 회의 예시 발언 ${index + 1}`,
    translation: `Sample technical meeting caption ${index + 1}`,
  })),
  {
    sequence: 87,
    input: "system",
    end_ms: 90000,
    original: "승인을 아직 받지 못했습니다.",
    translation: "Approval is still pending.",
  },
  {
    sequence: 104,
    input: "microphone",
    end_ms: 90000,
    original: "승인을 받은 뒤 배포를 시작합니다.",
    translation: "Deploy after approval.",
  },
  ...Array.from({ length: 5 }, (_, index) => ({
    sequence: 120 + index,
    input: "system",
    end_ms: 93000 + index * 3000,
    original: `후속 기술 설명 ${index + 1}`,
    translation: `Later technical notes ${index + 1}`,
  })),
];
const preferences = {
  text_model: "test-model",
  text_translation: false,
  selection_translation: false,
  rest_translation: false,
  live_transcription: new URLSearchParams(location.search).has("cloud"),
  live_translation: false,
};
const clipboard = [];
const exportsRequested = [];
const errors = [];
let callback = 0;
let events;
let stopped = false;
let denyResume = false;
let historyDeleted = false;
let failFirstRankRead = longSession;
let archive;
let previousArchive;
let q5Installed = longSession || meetingTrial || resultTrial;
const sessionCalls = { generated:0, starts: 0, stops: 0, resumes: 0 };
let rejectNextSave = false;
let version = 0;
const liveCaptions = [];
const bookmarks = new Set();
let finishSave;
let finishStop;
let holdStop = false;
function addCaption(caption, withTranslation = true) {
  const { original, translation, ...row } = caption;
  liveCaptions.push({ ...caption, translation: withTranslation ? translation : null });
  version++;
  events.onmessage({ kind: "original", ...row, text: original, after_speech_ms: 10 });
  if (withTranslation) {
    version++;
    events.onmessage({ kind: "translation", sequence: row.sequence, text: translation, after_speech_ms: 20 });
  }
}

function receipt() {
  return archive && { number: archive.number, revision: archive.revision, caption_count: archive.session.captions.length,
    caption_version: archive.session.caption_version, finished: archive.session.finished_at !== null };
}

const overlay = { opens: 0, frame: null, mouse: false };
window.captionCitationFixture = {
  overlay,
  reports: 0,
  retries: [],
  addPair(sequence, text, translated, input="system", end=sequence*500) {
    addCaption({ sequence,input, end_ms:end,original:text,translation:translated });
  },
  get startOptions() { return startOptions; },
  translationPackReady: !firstRun,
  diskSpace:firstRun?1000000:72000000000,
  partial:1,
  signal(input, level) { events.onmessage({ kind: "input_level", input, level }); },
  clipboard,
  exportsRequested,
  errors,
  sessionCalls,
  addLongCaptions() {
    for (let n = 1; n <= 650; n++) {
      addCaption({ sequence: n * 2, end_ms: n * 1000, input: "system",
        original: `기술 발언 ${n}번`, translation: `Technical line ${n}.` });
    }
  },
  confirmOlder() {
    addCaption({ sequence: 99, input: "system", end_ms: 89500, original: "늦게 확정", translation: "Late confirmation." });
    liveCaptions.sort((a,b) => a.sequence - b.sequence);
  },
  showLatePreview() {
    events.onmessage({ kind: "preview", sequence: 1, input: "microphone", text: "진행 중인 첫 발언" });
  },
  translateFirst(deliver) {
    const text = deliver ? "Revised first line." : "Committed during copy.";
    liveCaptions[0].translation = text;
    version++;
    if (deliver) events.onmessage({ kind: "translation", sequence: 2, text });
  },
  denyNextResume() { denyResume = true; },
  pauseForSleep() {
    events.onmessage({ kind: "finishing" }); // Device interruption races with the sleep notification.
    events.onmessage({ kind: "paused", automatic: true });
  },
  seedPreviousArchive() {
    previousArchive = {
      number: 41, revision: 1, title: "이전 네트워크 점검", created_at: createdAt - 60_000,
      session: { id: "earlier-session", created_at: createdAt - 60_000, finished_at: createdAt - 50_000,
        incomplete: false, source: "system", direction: "ko-ko",
        captions: [{ sequence: 1, input: "system", end_ms: 1300, original: "이전 연결 지연은 10ms였습니다." }] },
    };
  },
  failNextSave() { rejectNextSave = true; },
  sendPreview(sequence = 124, text = "다음") { events.onmessage({ kind: "preview", input: "system", sequence, text, after_speech_ms: 0 }); },
  discardPreview(sequence) { events.onmessage({ kind: "discarded", input: "system", sequence }); },
  appendNextCaption(withTranslation = true) { addCaption(captions[liveCaptions.length], withTranslation); },
  completeTranslation(sequence = 104) {
    const caption = liveCaptions.find(row => row.sequence === sequence);
    caption.translation = captions.find(row => row.sequence === sequence).translation;
    version++;
    events.onmessage({ kind: "translation", sequence, text: caption.translation, after_speech_ms: 20 });
  },
  finishRacingSave() {
    addCaption(captions.at(-1));
    finishSave();
  },
  get savePending() { return !!finishSave; },
  deferStop() { holdStop = true; },
  finishStopping() { finishStop(); },
  advanceRevision() {
    archive = { ...archive, revision: archive.revision + 1, title: "갱신된 기술 회의 기록" };
  },
};

Object.defineProperty(navigator, "clipboard", {
  value: {
    async writeText(text) {
      if (longSession) throw new Error("Long-session copy must begin a promised clipboard write during the click.");
      clipboard.push(text);
    },
    async write(items) {
      if (!window.captionCitationFixture.copyGesture) throw new Error("The clipboard write lost the click gesture.");
      clipboard.push(await (await items[0].getType("text/plain")).text());
    },
  },
});
window.addEventListener("error", event => errors.push(event.message));
window.addEventListener("unhandledrejection", event => errors.push(String(event.reason)));

window.__TAURI_INTERNALS__ = {
  transformCallback: () => ++callback,
  unregisterCallback() {},
  async invoke(command, args = {}) {
    switch (command) {
      case "unfinished_sessions": return new URLSearchParams(location.search).has("recovery") && !archive
        ? [{id:liveId,created_at:createdAt}] : [];
      case "recover_session":
        if (args.id !== liveId) throw new Error("Unexpected recovery target");
        archive={number:42,title:"복구한 시험 회의",created_at:createdAt,revision:2,
          session:{id:liveId,source:"system",direction:"ko-en",created_at:createdAt,finished_at:createdAt+3000,
            incomplete:true,captions:captions.slice(0,1),caption_version:2}};
        return receipt();
      case "bind_caption_shortcuts": overlay.keys = args.actions; return;
      case "unbind_caption_shortcuts": overlay.keys = null; return;
      case "open_caption_overlay":
        overlay.opens++;
        overlay.frame = args.frame;
        overlay.controls = args.controls;
        return;
      case "update_caption_overlay":
        if (args.id !== overlay.controls?.id) throw new Error("Stale caption panel update.");
        overlay.frame = args.frame;
        return;
      case "toggle_caption_mouse":
        overlay.mouse = !overlay.mouse;
        overlay.controls.onmessage(overlay.mouse ? "passthrough" : "interactive");
        return;
      case "close_caption_overlay":
        overlay.controls = null;
        overlay.frame = null;
        overlay.mouse = false;
        return;
      case "caption_permissions":return {microphone:"blocked",system:false};
      case "storage_status":return {freeBytes:window.captionCitationFixture.diskSpace,staleFiles:window.captionCitationFixture.partial,
        staleBytes:window.captionCitationFixture.partial*4000000,fp16Bytes:1624555275,q5Bytes:574041195,records:[2000000,1000000,3000000],fromImage:false};
      case "clean_model_temps":window.captionCitationFixture.partial=0;return [1,4000000];
      case "backup_before_update":
        if(!args.preferences["malimana.live-glossaries"]||args.preferences.secret)throw new Error("Invalid backup selection");
        window.captionCitationFixture.exported=args.preferences;
        return "/fixture/backup";
      case "load_web_backup":return window.captionCitationFixture.exported;
      case "app_version": return "0.1.51";
      case "compare_update_zip": return "0.1.52";
      case "preview_caption_term":
        if (accuracyTrial) return args.original.replace("점검표","체크리스트");
        if(!args.original.includes(args.heard)) throw new Error("Missing source phrase.");
        return args.original.replace("기술 회의","기술회의");
      case "validate_library_glossary_evidence":
        if (accuracyTrial && args.number===42 && args.candidates[0].sequence===1 && args.candidates[0].aliases[0]==="점검표")return;
        if(args.number!==42 || args.candidates[0].aliases[0]!=="기술 회의")throw new Error("Wrong term evidence.");
        return;
      case "technical_glossary":return args.topic === "identity" ? "Keycloak | Keycloak | 키클러" : args.topic === "database" ? "Oracle | Oracle | 오라클" : "DGX Spark | DGX Spark | 디지엑스 스파크\nRedis | Redis | 레디스";
      case "technical_review": {
        if (args.target.base !== editLog.length) throw new Error("stale review");
        if(pairTrial){
          const fixed=latestEdits.get(0)?.text;
          return {checked:[...checkedLines], lines:[
            {sequence:0,tokens:fixed?["0건"]:[],edited:fixed},
            {sequence:15,tokens:["0건"],edited:"민호는 0건입니다."}
          ],comparisons:fixed?[]:[
            {kind:"name_count",left:{sequence:0,text:"윈호는 열 건"},right:{sequence:15,text:"민호는 0건"}}
          ]};
        }
        if (!versions.length) return {checked:[],lines:[{sequence:1,tokens:["15ms"]}]};
        const edited=latestEdits.get(71)?.text;
        return {checked:[...checkedLines],lines:[
          {sequence:56,tokens:["3.7"],warnings:["원문과 교정본의 숫자·단위 또는 버전 표기가 다릅니다."],original_tokens:["3.1"]},
          {sequence:71,edited,suggestion:edited?null:"DGX Spark나 이런 거는",tokens:[]},
        ]};
      }
      case "check_technical_line":
        if(args.target.base !== editLog.length) throw new Error("stale mark");
        if (args.checked) checkedLines.add(args.sequence); else checkedLines.delete(args.sequence);
        return;
      case "validate_live_glossary": return;
      case "remember_live_glossary":
        if(args.id!==liveId) throw new Error("Wrong session");
        recordGlossary=args.glossary;
        return;
      case "meeting_glossary": return recordGlossary;
      case "set_meeting_glossary":
        if(!archive || args.number!==archive.number || args.revision!==archive.revision) throw new Error("Wrong record");
        recordGlossary=args.glossary;
        return;
      case "caption_refinements": return editions;
      case "refine_captions": {
        if(!stopped || !args.glossaryText.includes("Tech meeting"))throw new Error("Missing term or unfinished captions.");
        args.progress.onmessage([1,1]);
        const edition={edition:editions.length+1,source_revision:args.revision,model:"Qwen test",created_at:createdAt,review_count:1,corrected_count:1};
        editions.unshift(edition);
        return edition;
      }
      case "refined_caption_lines":
        return archive.session.captions.map(item=>({sequence:item.sequence,corrected:item.original.replace("기술 회의","기술회의"),
          translation:item.sequence===2?null:"Refined " + args.edition + " line " + item.sequence,warning:item.sequence===1?"등록 용어 확인":item.sequence===2?"응답 확인":null}));
      case "remove_model":
        if (args.model !== "whisper_turbo_q5") throw new Error("Wrong deletion target.");
        q5Installed=false; return;
      case "record_labels": return labels;
      case "label_record": labels=args.labels; return;
      case "remove_library_live":
        if(args.revision!==archive.revision)throw new Error("Missing revision.");
        trashed=archive;archive=undefined;return;
      case "list_trash":return trashed?[{...trashed,deleted_at:createdAt}]:[];
      case "restore_trash":archive={...trashed,revision:trashed.revision+1};trashed=undefined;return archive;
      case "caption_roster":
        if(!stopped)throw new Error("Participant load during capture");
        return roster;
      case "save_caption_roster":
        if(!stopped||args.number!==42||args.roster.version!==roster.version)throw new Error("Wrong participant base");
        roster={...args.roster,version:roster.version+1};
        return roster;
      case "caption_edit_version": return editLog.length;
      case "caption_edits":
        if(!stopped)throw new Error("Correction loaded while capturing");
        if(args.atVersion!=null){
          const snapshot=new Map();
          for(const edit of [...editLog].reverse()) if(edit.version<=args.atVersion)snapshot.set(edit.sequence,edit);
          return {version:args.atVersion,rows:[...snapshot.values()]};
        }
        return {version:editLog.length,rows:[...latestEdits.values()]};
      case "caption_quality":
        if(!args.jobId) throw new Error("Missing cancellable check");
        if (window.captionCitationFixture.holdQuality) {
          window.captionCitationFixture.pendingQuality=args.jobId;
          return new Promise(resolve=>{window.captionCitationFixture.finishQuality=resolve});
        }
        if (!stopped || args.target.base !== editLog.length) throw new Error("Review on stale or active session");
        if (accuracyTrial) return {flags:liveCaptions.filter(row=>/[$€]/.test(row.original)).map(row=>({sequence:row.sequence,money:true})),suggestions:latestEdits.size>=2?[{phrase:"점검표",replacement:"체크리스트",sequence:1,count:2}]:[]};
        if (!resultTrial) return {flags:[],suggestions:[]};
        return {flags:[
          ...(!latestEdits.get(5)?.translation ? [{ sequence:5, gap:"failed" }] : []),
          { sequence:7, repeated_from:5, ...(!latestEdits.get(7)?.translation ? {gap:"missing"} : {}) }
        ],suggestions:[]};
      case "caption_history":return editLog.filter(e=>e.sequence===args.sequence);
      case "change_caption": {
        if(!stopped||args.target.base!==editLog.length)throw new Error("Wrong correction version");
        checkedLines.delete(args.sequence);
        const old=editLog.find(e=>e.version===args.change.version);
        return pushEdit(args.sequence,args.change.text??old?.text??null,old?.translation??null);
      }
      case "cancel_caption_job":
        if(args.jobId===window.captionCitationFixture.pendingQuality){
          window.captionCitationFixture.finishQuality({flags:[],suggestions:[]});
          window.captionCitationFixture.qualityCancelled=true;
          return;
        }
        if(args.jobId===window.captionCitationFixture.pendingCheck) {
          window.captionCitationFixture.finishCheck([]);
          window.captionCitationFixture.canceled=true;
        }
        return;
      case "check_captions":
        if(window.captionCitationFixture.deferCheck){
          window.captionCitationFixture.pendingCheck=args.jobId;
          return new Promise(resolve=>{window.captionCitationFixture.finishCheck=resolve});
        }
        return [{sequence:1,reason:"인명·직함 대조"}];
      case "translate_selected":
        if (resultTrial) {
          if (!stopped || args.target.base !== editLog.length || args.sequences || !["failed","missing"].includes(args.gap))
            throw new Error("Incorrect retry range");
          const sequence = args.gap === "failed" ? 5 : 7;
          if (latestEdits.get(sequence)?.translation) throw new Error("Already translated");
          window.captionCitationFixture.retries.push(sequence);
          args.progress.onmessage([1,1]);
          return [pushEdit(sequence,null,"금요일까지 점검표를 공유하겠습니다.")];
        }
        if(args.sequences.join(",")!=="1"||!stopped||args.target.base!==1)throw new Error("Wrong selection");
        args.progress.onmessage([1,1]);return [pushEdit(1,latestEdits.get(1).text,"Corrected meeting")];
      case "note_versions":
        if (meetingTrial && !versions.length) {
          const note = addVersion({title:archive.title,date:"2026-12-12",attendees:"",entries:[
            {kind:"decision",text:"시험 결정",sequence:3,related_sequences:[1,2],owner:"",due:""}]});
          note.bookmarks=[...bookmarks];
        }
        return versions.slice();
      case "save_note":
        if(args.base!==versions.length) throw new Error("Stale notes.");
        {
          const correction=args.imported ? args.imported.correction : versions[0]?.correction;
          const note=addVersion(args.body);
          if(correction)note.correction=correction;
          return note;
        }
      case "restore_note":
        if(args.base!==versions.length) throw new Error("Stale restore.");
        return addVersion(versions.find(v=>v.edition===args.edition).body);
      case "suggest_export_name": {
        const o=args.options;
        if (!o.original && !o.translation && !o.minutes) throw new Error("no selection");
        const version = n => String(n).padStart(2,"0");
        const docType=versions.find(v=>v.edition===o.minutes)?.body.document_type;
        const suffix={education:"교육노트",lecture:"강연노트"}[docType]??"회의록";
        const notes = o.minutes ? "_"+suffix+"_v" + version(o.minutes) : "";
        const captions = o.original || o.translation ? "_" + (o.correction ? "자막교정" : o.translation ? "자막번역" : "자막원문") + "_s" + version(args.revision) : "";
        const variant = o.correction ? "_c"+version(o.correction) : o.refinement ? "_t"+version(o.refinement) : "";
        const channel = {microphone:"_마이크",system:"_시스템"}[o.input] ?? "";
        return "2026-12-13_검색API-배포검토"+notes+captions+variant+channel;
      }
      case "export_meeting":
        if(args.format!=="notion" && !args.fileStem)throw new Error("missing editable filename");
        if(args.format==="notion" && args.fileStem)throw new Error("Notion should skip file names");
        if (koreanTrial && args.number === 41 && args.format === "docx") {
          exportsRequested.push({...args.options, fileStem:args.fileStem, includeCharts:args.includeCharts});
          return args.fileStem+"_사본2.docx";
        }
        if(resultTrial && args.revision!==archive.revision) throw new Error("Stale export");
        if(resultTrial && !args.options.minutes && args.options.original && args.format === "docx") {
          exportsRequested.push({...args.options, fileStem:args.fileStem});
          return args.fileStem+"_사본2.docx";
        }
        if(args.options.correction===4&&args.options.original&&!args.options.refinement)return "docx";
        if(args.format==="notion"&&args.options.minutes===3&&!args.options.translation&&!args.options.original)return "# 시험 결정";
        if(args.format==="json"&&args.options.translation&&args.options.refinement===2&&!args.options.minutes)return "json";
        throw new Error("Wrong report options.");
      case "generate_caption_minutes":
        sessionCalls.generated++;
        throw new Error("Retired minutes generator invoked");
      case "openai_preferences": return preferences;
      case "model_install_status": return { managed:["whisper_turbo_q5"], job: null, models: [
        { model: "qwen_2b", installed: true, installedBytes: 1_280_835_840, runtimeReady: true },
        { model: "qwen_4b", installed: true, installedBytes: 2_740_000_000, runtimeReady: true },
        { model: "whisper_turbo_q5", installed: q5Installed, installedBytes: q5Installed ? 574_041_195 : null, runtimeReady: true },
        { model: "medium", installed: false, installedBytes: null, runtimeReady: true },
      ] };
      case "install_model":
        if (args.model !== "whisper_turbo_q5") throw new Error("Unexpected model installation.");
        q5Installed = true;
        return null;
      case "models": return {
        selected: "fixture.gguf", text_selected: null, available: ["fixture.gguf", "Qwen3.5-2B-Q4_K_M.gguf"], runtime_available: true,
      };
      case "rest_status":return null;
      case "library_draft_status":
        return structuredClone(window.captionCitationFixture.draftTicket ?? null);
      case "request_library_draft": {
        const f=window.captionCitationFixture;
        if(f.draftTicket || !f.selection || args.target.number!==f.selection.number ||
           args.target.revision!==f.selection.revision || args.target.view_id!==(f.agentAccess.shared_library.view?.id??null)) throw new Error("wrong request");
        f.draftTicket={base:resultTrial?versions.length:1,request_id:"one",document_type:args.documentType,ready:false};
        return structuredClone(f.draftTicket);
      }
      case "preview_library_draft": {
        const f=window.captionCitationFixture;
        if(!f.draftTicket?.ready||args.requestId!==f.draftTicket.request_id)throw new Error("missing receipt");
        if(f.pauseReview){
          await new Promise(resolve=>{f.resumeReview=resolve;});
          f.resumeReview=null;
        }
        return structuredClone(f.delivered);
      }
      case "cancel_library_draft": {
        const f=window.captionCitationFixture;
        if(!f.draftTicket||args.expectedReady!==f.draftTicket.ready||args.requestId!==f.draftTicket.request_id) throw new Error("wrong cancellation");
        f.draftTicket=null;return;
      }
      case "mcp_status":{
        const f=window.captionCitationFixture;
        const status=structuredClone(f.agentAccess??null);
        if(status?.shared_library)status.shared_library.draft_request=structuredClone(f.draftTicket);
        return status;
      }
      case "share_and_request_draft": {
        const {number,revision,correction,documentType}=args.approval;
        const f=window.captionCitationFixture;
        if(!stopped||!f.agentAccess||f.selection||number!==archive?.number||revision!==archive.revision ||
           (correction!=null && correction!==editLog.length))throw new Error("Wrong post-stop grant");
        const selection={number,revision,options:correction?{correction}:undefined};
        await window.__TAURI_INTERNALS__.invoke("set_library_mcp_share",{selection});
        f.draftTicket={base:versions.length,request_id:"one",document_type:documentType,ready:false};
        return window.__TAURI_INTERNALS__.invoke("mcp_status",{});
      }
      case "set_mcp": {
        const fixture=window.captionCitationFixture;
        if (fixture.failDisconnect && !args.enabled) {
          fixture.agentAccess.shared_library=null;
          fixture.failDisconnect=false;
          throw new Error("공유만 해제된 시험 오류");
        }
        fixture.agentAccess=args.enabled?{ executable:"/Applications/malimana.app/Contents/MacOS/malimana",
          link:args.reconnect?"/private/test profile/connection.json":null,socket:"session-only",key:"SECRET",shared_library:null }:null;
        return structuredClone(fixture.agentAccess);
      }
      case "set_library_mcp_share": {
        const fixture=window.captionCitationFixture;
        if (!fixture.agentAccess) throw new Error("Unexpected agent request");
        fixture.draftTicket=null;
        fixture.selection=args.selection;
        const selected=args.selection;
        fixture.agentAccess.shared_library=selected ? {
          number:selected.number,revision:selected.revision,title:"교정본",
          view:selected.options && {id:"fixture",...selected.options,glossary:!!selected.options.glossary}
        }:null;
        return structuredClone(fixture.agentAccess);
      }
      case "live_setup_status": return {
        whisperHintBytes:512,
        supported: true, microphoneBlocked: false, whisperRuntime: true, whisperSmall: !firstRun, whisperTurboFp16: !firstRun, whisperTurboQ5: q5Installed,
        device: {chip: "Apple M1", memoryGb: firstRun ? 8 : 16, osVersion: "26.2"},
        recommendedEngine: firstRun ? "whisper_turbo_q5" : "whisper_turbo_fp16",
        automaticEngine: firstRun ? "whisper_turbo_q5" : "whisper_turbo_fp16",
      };
      case "apple_speech_status":
        if (!args.translationOnly) return "model_missing";
        return window.captionCitationFixture.translationPackReady ? "ready" : "translation_missing";
      case "pick_audio_folder":
        return window.captionCitationFixture.audioChoice ?? null;
      case "reveal_last_audio":
        window.captionCitationFixture.revealed = true;
        return null;
      case "start_live_translation":
        sessionCalls.starts++;
        startOptions=args;
        if (("minutesAfterStop" in args) || ("autoSave" in args) || ((meetingTrial || legacyAuto) && !args.saveOnStop)) throw new Error("Missing session policy.");
        if (!longSession && (!q5Installed || args.engine !== "whisper_turbo_q5")) throw new Error("Expected explicit Whisper Turbo Q5.");
        if (args.whisperTranslator !== "apple") throw new Error("Expected the selected Apple translator.");
        if (!longSession && (args.source !== "both" || args.direction !== (trialDirection))) {
          throw new Error("The fixture expects both inputs and the selected caption direction.");
        }
        events = args.events;
        events.onmessage({ kind: "engine_selected", engine: args.engine });
        if (resultTrial) {
          const now = Date.now;
          Date.now = () => now() - 650000;
          try { events.onmessage({ kind: "session_started", id: liveId }); }
          finally { Date.now = now; }
        } else events.onmessage({ kind: "session_started", id: liveId });
        events.onmessage({ kind: "capturing" });
        if (accuracyTrial || resultTrial && new URLSearchParams(location.search).has("empty")) return 21;
        if (resultTrial) {
          addCaption({sequence:1,input:"system",end_ms:9000,original:"Installation testing begins next week.",translation:"다음 주부터 설치 시험을 시작합니다."});
          addCaption({sequence:5,input:"system",end_ms:34000,original:"I will share the checklist by Friday.",translation_error:"번역 시간 초과"},false);
          events.onmessage({kind:"translation_unavailable",sequence:5,message:"번역 시간 초과"});
          version++;
          addCaption({sequence:7,input:"microphone",end_ms:35500,original:"I will share the checklist by Friday!"},false);
          events.onmessage({kind:"skipped"});
          addCaption({sequence:11,input:"system",end_ms:649000,original:"We will decide the rest of the schedule at the next meeting.",translation:"남은 일정은 다음 회의에서 결정하겠습니다."});
        } else if (!longSession) captions.slice(0, -5).forEach(row => addCaption(row, row.sequence !== 104));
        return 21;
      case "list_live_sessions":
        return historyDeleted ? [] : [{ id: liveId, source: "both", direction: trialDirection, created_at: createdAt, finished_at: createdAt + 650000 }];
      case "delete_live_session":
        historyDeleted = true;
        return null;
      case "open_live_session":
        return { boundary_checks: longSession && args.withSpellings ? {[liveCaptions[1].sequence]:liveCaptions[0].sequence} : undefined,
          spellings: longSession && args.withSpellings ? {[liveCaptions[0].sequence]:"억세 토큰으로 접속합니다.",[liveCaptions.at(-1).sequence]:"억세 토큰을 갱신합니다."} : undefined, id: liveId, source: "both", direction: trialDirection, created_at: createdAt, finished_at: stopped ? createdAt + 650000 : null, captions: structuredClone(liveCaptions) };
      case "caption_bookmarks": return [...bookmarks];
      case "set_caption_bookmark":
        if (args.id !== liveId || !liveCaptions.some(row => row.sequence === args.sequence)) throw new Error("Invalid bookmark");
        if (args.marked) bookmarks.add(args.sequence);
        else bookmarks.delete(args.sequence);
        return null;
      case "bookmarked_rows": {
        const rows = liveCaptions.filter(row => bookmarks.has(row.sequence) &&
          [row.original,row.translation,String(row.sequence)].some(value=>value?.toLowerCase().includes(args.query.toLowerCase())));
        return [structuredClone(rows.slice(args.page*25,args.page*25+25)),rows.length];
      }
      case "live_caption_rank":
        if (failFirstRankRead) {
          failFirstRankRead = false;
          throw new Error("Temporary caption read failure.");
        }
        return liveCaptions.slice(0, args.observed).filter(row => row.sequence < args.sequence).length;
      case "live_caption_page":
        return structuredClone(liveCaptions.slice(args.offset, args.offset + 100));
      case "stop_live_translation":
        sessionCalls.stops++;
        if (holdStop) await new Promise(resolve => { finishStop = resolve; });
        stopped = true;
        if (startOptions.audioToken === "once") {
          const channel = events;
          channel.onmessage({kind:"audio_save_pending"});
          window.captionCitationFixture.finishAudio = () => channel.onmessage({kind:"audio_saved",path:"/회의 자료/교육.m4a",partial:false});
        }
        if ((meetingTrial || legacyAuto) && startOptions.saveOnStop) {
          const final=await window.__TAURI_INTERNALS__.invoke("save_live_to_library",{id:liveId});
          events.onmessage({kind:"library_saved",receipt:final});
        }
        events.onmessage({ kind: "stopped" });
        return null;
      case "set_live_paused":
        if (args.token !== 21 || stopped) throw new Error("Pause targeted a different session.");
        if (!args.paused && denyResume) {
          denyResume = false;
          events.onmessage({ kind: "permission_required", input: "microphone" });
          events.onmessage({ kind: "paused", automatic: true, message: "마이크 입력을 다시 확인해 주세요." });
          return null;
        }
        if (!args.paused) sessionCalls.resumes++;
        events.onmessage({ kind: args.paused ? "paused" : "capturing" });
        return null;
      case "finished_caption_summary":
        window.captionCitationFixture.reports++;
        if(!stopped || args.id!==liveId) throw new Error("Result before stop");
        return {duration_ms:resultTrial?665000:650000,captions:liveCaptions.length,bilingual:true,failed:resultTrial?1:0,
          missing:resultTrial?1:0,failed_times:resultTrial?[34000]:[],missing_times:resultTrial?[35500]:[],repeated:resultTrial?1:0,incomplete:resultTrial};
      case "live_save_receipt": return receipt() ?? null;
      case "save_live_to_library": {
        if (args.id !== liveId) throw new Error("Incorrect session.");
        if (rejectNextSave) { rejectNextSave = false; throw new Error("시험 저장 실패"); }
        archive = {
          number: 42,
          revision: (archive?.revision ?? 0) + 1,
          title: "기술 회의 기록",
          created_at: createdAt,
          session: {
            id: liveId, created_at: createdAt, finished_at: stopped ? createdAt + (resultTrial?650000:captions.at(-1).end_ms) : null,
            incomplete: resultTrial, source: "both", direction: trialDirection, engine: "whisper_turbo_q5", whisper_translator: "apple", captions: structuredClone(liveCaptions), caption_version: version,
          },
        };
        const saved = receipt();
        if (saved.revision === 2) await new Promise(resolve => { finishSave = resolve; });
        finishSave = null;
        return saved;
      }
      case "search_library_captions":
      case "list_library":
        if(filterTrial){
          const f=window.captionCitationFixture;
          const {document_status:s,document_type:t}=f.lastFilter=args.filter??{};
          const saved=(!s||s==="completed") && (!t||t==="meeting");
          const requested=(!s||s===(f.draftTicket.ready?"arrived":"waiting")) && (!t||t==="education");
          const match=saved||requested;
          if(command==="search_library_captions"){
            const hit={number:41,revision:1,created_at:createdAt,title:"시험",sequence:1,end_ms:1300,excerpt:"연결 지연",field:"original"};
            if(!match||args.query!=="지연")return {hits:[],next:null};
            if(f.paging&&args.cursor){
              await new Promise(resolve=>{f.releasePage=resolve;});
              f.pageDone=true;
              return {hits:[{...hit,sequence:2,end_ms:2000}],next:null};
            }
            return {hits:[hit],next:f.paging?hit:null};
          }
          return match?[{...previousArchive,document:{edition:1,document_type:"meeting"}}]:[];
        }
        if(command!=="list_library")throw new Error("Unexpected caption lookup");
        if(args.filter?.scope==="minutes")return archive&&args.query==="시험 결정"&&args.filter.favorite&&labels.favorite?[{...archive,labels}]:[];
        return [archive, previousArchive].filter(item => item && (!args.query || args.query === `#${item.number}`)).map(item=>{
          const latest=item.number===(koreanTrial?41:42)?versions[0]:undefined;
          return {...item,document:latest?{edition:latest.edition,document_type:latest.body.document_type??"meeting"}:null};
        });
      case "rename_library_item":
        if (!resultTrial || archive?.number!==args.number) throw new Error("Unexpected rename");
        archive={...archive, title:args.title,revision:archive.revision+1};
        return {...archive,session:undefined};
      case "open_library_live": {
        const item = [archive, previousArchive].find(record => record?.number === args.number);
        if (!item) throw new Error("Missing fixture archive.");
        if (resultTrial && args.revision!==undefined && args.revision!==item.revision) throw new Error("Stale shortcut after rename");
        return item;
      }
      case "export_library_captions":
        if (args.number !== archive?.number || args.revision !== archive.revision) throw new Error("Wrong export revision");
        if(!args.fileStem) throw new Error("no caption name");
        exportsRequested.push({format: args.format, input: args.input,fileStem:args.fileStem});
        return args.fileStem+"."+args.format;
      case "resolve_library_citation": {
        const { number, revision, sequence } = args.citation;
        if (archive?.number !== number) return { kind: "missing_record" };
        const hasCaption = archive.session.captions.some(caption => caption.sequence === sequence);
        if (archive.revision !== (args.acceptedRevision ?? revision)) return {
          kind: "version_mismatch", current_revision: archive.revision, has_caption: hasCaption,
        };
        return hasCaption ? { kind: "opened", snapshot: archive } : { kind: "missing_caption" };
      }
      default:
        throw new Error(`Unexpected fixture command ${command}`);
    }
  },
};

if (koreanTrial) {
  stopped = true;
  localStorage.setItem("malimana.caption-setup-dismissed", "1");
  window.captionCitationFixture.seedPreviousArchive();
  if (filterTrial) {
    const f=window.captionCitationFixture;
    f.agentAccess={key:"TEST",socket:"test",executable:"mock",shared_library:{number:41,revision:1,title:"이전 네트워크 점검"}};
    f.draftTicket={request_id:"pending",document_type:"education",ready:false,base:1};
    addVersion({title:"기술 검토",date:"2026-12-13",attendees:"",entries:[{kind:"summary",sequence:1,text:"연결 지연"}]});
  }
  if (new URLSearchParams(location.search).has("draft")) {
    previousArchive.session.captions = [0,2,4,6,8,10,12,14,16,18].map(sequence=>({
      sequence, input:"system", end_ms:sequence*1000,original:"원래 발언 "+sequence+" "+("한국어 기술 설명 ".repeat(10))
    }));
    pushEdit(0,"작성 당시의 교정문",null);
    pushEdit(0,"문서 저장 이후의 교정문",null);
    const entry=(sequence,text,related_sequences)=>({kind:"summary",sequence,text,related_sequences,owner:"",due:""});
    const note=addVersion({document_type:"lecture",title:"서비스 검토",date:"2026-12-13",attendees:"",
      entries:[entry(0,"첫 문장입니다.",[2,4,6,8,10,12,14,16]),entry(18,"다음 문장입니다.",[0]),entry(12,"다른 항목",[])]});
    note.correction=1;
  }
  if(pairTrial){
    previousArchive.session.captions=[
      {sequence:0,original:"윈호는 열 건입니다.",end_ms:2100,input:"system"},
      {sequence:7,original:"집계 방식을 바꿉니다.",end_ms:8300,input:"system"},
      {sequence:15,original:"민호는 영 건입니다.",end_ms:63500,input:"system"}
    ];
  }
  if (new URLSearchParams(location.search).has("verify")) {
    window.captionCitationFixture.agentAccess={key:"TEST",socket:"test",executable:"mock",shared_library:null};
    const entries=["문장이 여기서 끊기기도","그런 게 QN 3.7","DJX파크나 이런 거는"].map((text,i)=>({
      kind:"summary",text,sequence:[37,56,71][i],owner:"",due:""
    }));
    previousArchive.session.captions=[{sequence:33,original:"GPU 메모리는 512GB입니다."},...entries,{sequence:74,original:"두 대로 점검합니다."}]
      .map(({sequence,original,text})=>({sequence,original:original??text,input:"system",end_ms:sequence*1000}));
    addVersion({title:"AI 인프라 검토",date:"2026-12-13",attendees:"",entries:entries.map(e=>e.sequence===71?{...e,text:"DGX Spark나 이런 거는"}:e)});
    const note=addVersion({title:"AI 인프라 검토",date:"2026-12-13",attendees:"",entries});
    note.missed=0;
    note.outline={highlights:[],context:[37,56,71],sections:[{title:"문맥 확인",entries:[0,1,2]}]};
  }
  if (new URLSearchParams(location.search).has("outline")) {
    const entries = [
      { kind:"summary", text:"검색 API 2.4.1 연결이 끊겼습니다.", sequence:1 },
      { kind:"action", text:"로그 분석", owner:"민지", sequence:7 },
      { kind:"open", text:"정식 배포 날짜는 미정입니다.", sequence:9 },
      { kind:"action", text:"복구 시험", owner:"민지", sequence:12 },
    ].map(row=>({owner:"",due:"",...row}));
    previousArchive.session.captions = entries.map(row=>({sequence:row.sequence,input:"system",end_ms:row.sequence*1300,original:row.text}));
    entries[0].related_sequences=[7];
    const note=addVersion({title:"API 장애 검토",date:"2026-12-13",attendees:"",entries});
    note.missed=0;
    note.outline={
      highlights:[0,1,2].map((entry,i)=>({entry,label:["문제","할 일","미결"][i],text:entries[entry].text})),
      sections:[{title:"문제",entries:[0]},{title:"할 일 · 민지",entries:[1,3]},{title:"미결 사항",entries:[2]}],
    };
  }
}
await import("/src/main.tsx");
