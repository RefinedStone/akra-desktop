import { randomUUID } from "node:crypto";
import { mkdirSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { dirname } from "node:path";

export interface DelegatedChatPreference {
  enabled: boolean;
  error?: "settings_unreadable" | "settings_save_failed";
}

/** This permission must be durable before enabling; ordinary appearance settings are best-effort. */
export function saveDelegatedChatPreference(path: string, enabled: boolean): void {
  mkdirSync(dirname(path), { recursive: true });
  const temporary = `${path}.${randomUUID()}.tmp`;
  try {
    writeFileSync(temporary, JSON.stringify({ version: 1, enabled }) + "\n", { encoding: "utf8", mode: 0o600, flag: "wx" });
    renameSync(temporary, path);
  } finally {
    rmSync(temporary, { force: true });
  }
}

/** Import the old explicit opt-in once. An existing false or unreadable setting never falls back to env. */
export function loadDelegatedChatPreference(path: string, legacyOptIn: boolean): DelegatedChatPreference {
  try {
    const value: unknown = JSON.parse(readFileSync(path, "utf8"));
    if (typeof value !== "object" || value === null || Array.isArray(value)
        || !("version" in value) || value.version !== 1
        || !("enabled" in value) || typeof value.enabled !== "boolean") {
      return { enabled: false, error: "settings_unreadable" };
    }
    return { enabled: value.enabled };
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code !== "ENOENT") return { enabled: false, error: "settings_unreadable" };
    try {
      saveDelegatedChatPreference(path, legacyOptIn);
      return { enabled: legacyOptIn };
    } catch {
      return { enabled: false, error: "settings_save_failed" };
    }
  }
}
