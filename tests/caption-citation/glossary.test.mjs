import test from "node:test";
import assert from "node:assert/strict";
import { addGlossaryCandidates, glossaryRequest, parseGlossaryCandidates } from "../../src/glossary-candidates.ts";

const source = { number: 7, revision: 2, captions: [
  {sequence: 0, original: "키클러를 확인했어요."}, {sequence: 5, original: "ITP 일정입니다."}] };
function parse(sequence, alias, spelling) {
  return parseGlossaryCandidates(JSON.stringify({number: 7, revision: 2, candidates: [
    {sequence, korean: spelling, english: spelling, aliases: [alias]}]}), source);
}
test("reject an ambiguous replacement of a distinct short acronym", () => {
  assert.throws(() => parse(5,"ITP","IdP"), /약어/);
  for (const [korean, english] of [["IdP","ITP"],["ITP","IdP"],["MB","Mb"]]) {
    const request = JSON.stringify({number: 7,revision: 2,candidates:[{korean,english,sequence:5,aliases:[]}]});
    assert.throws(()=>parseGlossaryCandidates(request,source), /약어/);
  }
});
test("approved candidates keep the exact source and do not multiply when saved twice", () => {
  const terms=parse(0,"키클러","Keycloak");
  const first=addGlossaryCandidates("",[],terms,source);
  const again=addGlossaryCandidates(first.text,first.evidence,terms,source);
  assert.equal(first.text,"Keycloak | Keycloak | 키클러");
  assert.equal(first.evidence[0].sequence,0);
  assert.deepEqual(first,again);
  assert.ok(glossaryRequest(7,2).includes("$malimana"));
});
