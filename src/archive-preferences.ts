export const archivePreferencesKey = "malimana.meeting-preferences";
export type ArchivePreferences = { saveOnStop: boolean };

export function archivePreferences(raw: string): ArchivePreferences {
  const value = JSON.parse(raw);
  if (!value || (value.autoSave === undefined && value.saveOnStop === undefined) ||
      (value.autoSave !== undefined && typeof value.autoSave !== "boolean") ||
      (value.saveOnStop !== undefined && typeof value.saveOnStop !== "boolean") ||
      (value.minutes !== undefined && !["auto", "manual", "off"].includes(value.minutes))) {
    throw new Error("보관함 저장 설정을 확인하세요.");
  }
  // Respect either former opt-in. An explicit final-save preference supersedes legacy minutes.
  return { saveOnStop: value.autoSave === true || (value.saveOnStop ?? (value.minutes === "auto")) };
}

export function normalizedArchiveSettings(raw: string) {
  return JSON.stringify(archivePreferences(raw));
}
