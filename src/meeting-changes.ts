import type { Entry } from "./MeetingEditor";

export type Change = { before?: Entry; after?: Entry };

// Claim exact matches first, then the same work with revised fields.
// If several different tasks share a caption, don't guess which was renamed.
export function meetingChanges(before: Entry[], after: Entry[]): Change[] {
  const pairs = new Map<number, number>();
  const used = new Set<number>();
  const identical = new Set<number>();
  function pass(key: (e: Entry) => unknown[], exact = false, unique = false) {
    const indices = new Map<string, number[]>();
    const counts = new Map<string, number>();
    const id = (e: Entry) => JSON.stringify([e.sequence, ...key(e)]);
    before.forEach((e, i) => {
      if (used.has(i) || (!exact && e.sequence == null)) return;
      const k = id(e);
      const bucket = indices.get(k) ?? [];
      bucket.push(i);
      indices.set(k, bucket);
    });
    if (unique)
      after.forEach((e, i) => {
        if (!pairs.has(i)) counts.set(id(e), (counts.get(id(e)) ?? 0) + 1);
      });
    after.forEach((e, i) => {
      if (pairs.has(i)) return;
      const k = id(e),
        bucket = indices.get(k);
      if (!bucket?.length || (unique && (bucket.length !== 1 || counts.get(k) !== 1))) return;
      const j = bucket.pop()!;
      pairs.set(i, j);
      used.add(j);
      if (exact) identical.add(i);
    });
  }
  pass((e) => [e.related_sequences ?? [], e.kind, e.section, e.text, e.owner, e.due], true);
  pass((e) => [e.kind, e.text, e.owner], false, true);
  pass((e) => [e.kind, e.text], false, true);
  pass((e) => [e.text], false, true);
  pass((e) => [e.kind], false, true);
  pass(() => [], false, true);
  const result: Change[] = [];
  after.forEach((entry, i) => {
    if (identical.has(i)) return;
    const j = pairs.get(i);
    result.push(j === undefined ? { after: entry } : { before: before[j], after: entry });
  });
  before.forEach((entry, i) => {
    if (!used.has(i)) result.push({ before: entry });
  });
  return result;
}
