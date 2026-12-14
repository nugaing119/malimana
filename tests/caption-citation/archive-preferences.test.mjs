import test from "node:test";
import assert from "node:assert/strict";
import { archivePreferences, normalizedArchiveSettings } from "../../src/archive-preferences.ts";

test("old periodic saves and legacy minutes migrate to a single final save", () => {
  for (const old of [
    { autoSave: true, saveOnStop: false },
    { autoSave: true, minutes: "off" },
    { autoSave: false, minutes: "auto" },
    { autoSave: false, saveOnStop: true },
  ]) {
    const raw = JSON.stringify(old);
    assert.deepEqual(archivePreferences(raw), { saveOnStop: true });
    assert.equal(normalizedArchiveSettings(raw), '{"saveOnStop":true}');
  }
});

test("manual mode stays manual and current settings round-trip", () => {
  for (const old of [{ autoSave: false }, { autoSave: false, minutes: "manual" },
    { autoSave: false, minutes: "off" }, { autoSave: false, saveOnStop: false }]) {
    assert.deepEqual(archivePreferences(JSON.stringify(old)), { saveOnStop: false });
  }
  for (const saveOnStop of [false, true]) {
    const raw = JSON.stringify({ saveOnStop });
    assert.equal(normalizedArchiveSettings(raw), raw);
  }
});

test("invalid archive backups cannot silently enable saving", () => {
  for (const value of [{}, null, { autoSave: "true" }, { saveOnStop: 1 },
    { autoSave: true, saveOnStop: null }, { autoSave: true, minutes: "unexpected" }]) {
    assert.throws(() => normalizedArchiveSettings(JSON.stringify(value)));
  }
});
