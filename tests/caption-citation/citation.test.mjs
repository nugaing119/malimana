import test from "node:test";
import assert from "node:assert/strict";
import { formatLibraryCitation, parseLibraryCitation } from "../../src/library.ts";

test("raw citations and imported caption zero", () => {
  const ref = formatLibraryCitation({number:42,revision:3},87);
  assert.equal(ref, "#0042, 버전 3, 발언 순번 87");
  assert.deepEqual(parseLibraryCitation(ref), { number:42, revision:3, sequence:87 });
  assert.deepEqual(parseLibraryCitation("보관함 #42 / 버전 3 / 자막 순번 0"), { number:42, revision:3, sequence:0 });
});

test("one timestamped agent citation retains the correction separately from the archive revision", () => {
  for (const text of [
    "#0042, 버전 3, 발언 순번 0 · 교정본 2 · 종료 00:01:30",
    "`#42 · 버전 3 · 교정본 2 · 발언 순번 0 · 종료 시각 00:01:30.150`",
  ]) assert.deepEqual(parseLibraryCitation(text), {number:42,revision:3,sequence:0,correction:2});
  assert.deepEqual(parseLibraryCitation("#1, 버전 1, 발언 순번 8 · 종료 120:05:02"),
    {number:1,revision:1,sequence:8});
});

test("ambiguous, invalid and multiple records are rejected", () => {
  for (const text of [
    "#0 버전 3 발언 순번 1", "#1 버전 0 발언 순번 1", "#1 버전 2 발언 순번 -1",
    "#1 버전 3 발언 순번 9007199254740992", "#1 버전 3 발언 순번 5 · 교정본 0",
    "#1 버전 3 교정본 1 발언 순번 5 · 교정본 2", "#1 버전 3 발언 순번 1 · 종료 00:60:00",
    "#1 버전 3 발언 순번 1\n#2 버전 1 발언 순번 2", "#1 버전 3 발언 순번 1 뒤에 설명",
  ]) assert.throws(()=>parseLibraryCitation(text), text);
});
