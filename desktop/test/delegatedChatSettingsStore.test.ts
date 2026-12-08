import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { loadDelegatedChatPreference, saveDelegatedChatPreference } from "../src/main/delegatedChatSettingsStore";

const homes: string[] = [];
function path() {
  const home = mkdtempSync(join(tmpdir(), "akra-chat-settings-"));
  homes.push(home);
  return join(home, "delegated-chat-settings.json");
}
afterEach(() => { for (const home of homes.splice(0)) rmSync(home, { recursive: true, force: true }); });

describe("durable delegated chat opt-in", () => {
  it("starts off and does not let a later environment variable override that choice", () => {
    const file = path();
    expect(loadDelegatedChatPreference(file, false)).toEqual({ enabled: false });
    expect(JSON.parse(readFileSync(file, "utf8"))).toEqual({ version: 1, enabled: false });
    expect(loadDelegatedChatPreference(file, true)).toEqual({ enabled: false });
  });

  it("imports an existing explicit environment opt-in once and preserves a subsequent off across restart", () => {
    const file = path();
    expect(loadDelegatedChatPreference(file, true)).toEqual({ enabled: true });
    expect(loadDelegatedChatPreference(file, false)).toEqual({ enabled: true });
    saveDelegatedChatPreference(file, false);
    expect(loadDelegatedChatPreference(file, true)).toEqual({ enabled: false });
  });

  it.each(["{", "null", "[]", '{"version":2,"enabled":true}', '{"version":1,"enabled":"true"}'])(
    "does not migrate over invalid persisted data: %s", value => {
      const file = path();
      writeFileSync(file, value);
      expect(loadDelegatedChatPreference(file, true)).toEqual({ enabled: false, error: "settings_unreadable" });
      expect(readFileSync(file, "utf8")).toBe(value);
    },
  );

  it("does not enable when the initial permission cannot be stored", () => {
    const file = path();
    writeFileSync(file, "not a directory");
    expect(loadDelegatedChatPreference(join(file, "settings.json"), true)).toMatchObject({ enabled: false });
    expect(() => saveDelegatedChatPreference(join(file, "settings.json"), true)).toThrow();
  });

  it("can repair an unreadable setting with an explicit off", () => {
    const file = path();
    writeFileSync(file, "broken");
    saveDelegatedChatPreference(file, false);
    expect(loadDelegatedChatPreference(file, true)).toEqual({ enabled: false });
  });
});
