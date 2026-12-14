import assert from "node:assert/strict";
import test from "node:test";
import { meetingChanges } from "../../src/meeting-changes.ts";

const task = (text, due, sequence = 4) => ({ kind: "action", sequence, text, owner: "민지", due });

test("same source: match a revised deadline to the surviving task", () => {
  const a = task("배포", "월요일");
  const b = task("롤백", "화요일");
  const c = task("롤백", "수요일");
  assert.deepEqual(meetingChanges([a, b], [c]), [{ before: b, after: c }, { before: a }]);
});

test("keep exact duplicates, reorder and evidence changes distinct", () => {
  const a = task("배포", "월요일");
  const b = task("롤백", "화요일");
  assert.deepEqual(meetingChanges([a, b], [b, a]), []);
  assert.equal(meetingChanges([a, { ...a }], [a]).length, 1);
  const changed = { ...b, related_sequences: [2] };
  assert.deepEqual(meetingChanges([a, b], [a, changed]), [{ before: b, after: changed }]);
  assert.deepEqual(meetingChanges([a], [{ ...a, sequence: 9 }]), [{ after: { ...a, sequence: 9 } }, { before: a }]);
});
