import { describe, expect, it } from "vitest";
import { newerDelegatedChatSettings, type DelegatedChatSettingsState } from "../src/shared/delegatedChatSettings";

describe("delegated settings response ordering", () => {
  const on: DelegatedChatSettingsState = { enabled: true, active: true, reason: null, revision: 2 };
  const off: DelegatedChatSettingsState = { enabled: false, active: false, reason: "disabled", revision: 3 };
  it("keeps another window's disable when an old successful enable reply arrives", () => {
    expect(newerDelegatedChatSettings(off, on)).toBe(off);
  });
  it("accepts first state and a newer change", () => {
    expect(newerDelegatedChatSettings(null, on)).toBe(on);
    expect(newerDelegatedChatSettings(on, off)).toBe(off);
  });
});
