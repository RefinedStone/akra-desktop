import { mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { rename, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { describe, expect, it } from "vitest";

import { DEFAULT_SETTINGS, loadSettings, normalizeUrl, profilePartition, saveSettings, validateSettings, withoutProfile, type BrowserSettingsWriter } from "../src/main/browserSettings";
import { profileIdFromName } from "../src/renderer/browser/profileId";

describe("browser address", () => {
  it("opens only http(s) and about:blank", () => {
    expect(normalizeUrl("qa.example.com/login")).toBe("https://qa.example.com/login");
    expect(normalizeUrl("localhost:5173")).toBe("http://localhost:5173/");
    expect(normalizeUrl("127.0.0.1:8080/a")).toBe("http://127.0.0.1:8080/a");
    expect(normalizeUrl("  https://example.com  ")).toBe("https://example.com/");
    expect(normalizeUrl("about:blank")).toBe("about:blank");
    for (const blocked of ["file:///C:/Windows/win.ini", "javascript:alert(1)", "chrome://settings", "two words", "nodot", ""]) {
      expect(normalizeUrl(blocked)).toBeNull();
    }
  });
});

describe("browser profiles and presets", () => {
  it("keeps each profile in its own persistent partition", () => {
    expect(profilePartition("qa-admin")).toBe("persist:akra-browser-qa-admin");
    expect(() => profilePartition("../escape")).toThrow();
    expect(() => profilePartition("Upper")).toThrow();
  });

  it("removes a profile with its presets, but never the last or an unknown one", () => {
    const preset = (profileId: string) => ({ name: profileId, url: "https://example.com/", profileId });
    const settings = { profiles: [{ id: "default", name: "기본" }, { id: "qa", name: "QA" }], presets: [preset("default"), preset("qa")] };
    const left = withoutProfile(settings, "qa");
    expect(left).toEqual({ profiles: [{ id: "default", name: "기본" }], presets: [preset("default")] });
    for (const id of ["default", "none", undefined]) expect(() => withoutProfile(left, id)).toThrow("지울 수 없습니다");
  });

  it("makes profile ids from names without collisions", () => {
    expect(profileIdFromName("QA Admin", [])).toBe("qa-admin");
    expect(profileIdFromName("QA Admin", ["qa-admin"])).toBe("qa-admin-2");
    expect(profileIdFromName("학습자", [])).toBe("profile");
  });

  it("drops invalid entries and presets of unknown profiles", () => {
    const settings = validateSettings({
      profiles: [{ id: "qa", name: " QA " }, { id: "qa", name: "dup" }, { id: "Bad Id", name: "x" }, { id: "empty", name: "" }],
      presets: [
        { name: "login", url: "qa.example.com", profileId: "qa" },
        { name: "unknown profile", url: "https://a.example", profileId: "nope" },
        { name: "bad url", url: "file:///etc/passwd", profileId: "qa" },
      ],
    });
    expect(settings).toEqual({
      profiles: [{ id: "qa", name: "QA" }],
      presets: [{ name: "login", url: "https://qa.example.com/", profileId: "qa" }],
    });
    expect(validateSettings(null)).toEqual(DEFAULT_SETTINGS);
  });

  it("serializes interleaved saves to the same path and keeps the last submitted settings", async () => {
    const folder = mkdtempSync(join(tmpdir(), "akra-browser-concurrent-"));
    const path = join(folder, "settings.json");
    let unblockFirst!: () => void;
    let firstWriteStarted!: () => void;
    const blockedFirst = new Promise<void>((resolve) => { unblockFirst = resolve; });
    const firstStarted = new Promise<void>((resolve) => { firstWriteStarted = resolve; });
    const calls: string[] = [];
    let writes = 0;
    const writer: BrowserSettingsWriter = {
      write: async (temporary, content) => {
        const index = ++writes;
        calls.push(`write:${index}`);
        if (index === 1) {
          firstWriteStarted();
          await blockedFirst;
        }
        await writeFile(temporary, content, "utf8");
      },
      replace: async (temporary, target) => {
        calls.push(`rename:${writes}`);
        await rename(temporary, target);
      },
    };
    try {
      const firstSettings = { profiles: [{ id: "first", name: "First" }], presets: [] };
      const lastSettings = { profiles: [{ id: "last", name: "Last" }], presets: [] };
      const first = saveSettings(path, firstSettings, writer);
      await firstStarted;
      const second = saveSettings(path, lastSettings, writer);
      try {
        await Promise.resolve();
        await Promise.resolve();
        expect(calls).toEqual(["write:1"]); // The second save cannot overwrite the first temp file.
      } finally {
        unblockFirst();
      }
      expect(await Promise.all([first, second])).toEqual([firstSettings, lastSettings]);
      expect(calls).toEqual(["write:1", "rename:1", "write:2", "rename:2"]);
      expect(await loadSettings(path)).toEqual(lastSettings);
    } finally {
      unblockFirst();
      rmSync(folder, { recursive: true, force: true });
    }
  });

  it("continues queued saves when an earlier write fails", async () => {
    const folder = mkdtempSync(join(tmpdir(), "akra-browser-recovery-"));
    const path = join(folder, "settings.json");
    try {
      const writer: BrowserSettingsWriter = {
        write: async () => { throw new Error("disk busy"); },
        replace: async () => undefined,
      };
      const first = saveSettings(path, DEFAULT_SETTINGS, writer);
      const second = saveSettings(path, { profiles: [{ id: "recovered", name: "Recovered" }], presets: [] });
      await expect(first).rejects.toThrow("disk busy");
      await expect(second).resolves.toMatchObject({ profiles: [{ id: "recovered" }] });
      expect(await loadSettings(path)).toMatchObject({ profiles: [{ id: "recovered" }] });
    } finally {
      rmSync(folder, { recursive: true, force: true });
    }
  });

  it("saves through a temporary file and loads defaults from a broken file", async () => {
    const folder = mkdtempSync(join(tmpdir(), "akra-browser-"));
    try {
      const path = join(folder, "browser-settings.json");
      expect(await loadSettings(path)).toEqual(DEFAULT_SETTINGS);
      const saved = await saveSettings(path, { profiles: [{ id: "qa", name: "QA" }], presets: [] });
      expect(JSON.parse(readFileSync(path, "utf8"))).toEqual(saved);
      expect(await loadSettings(path)).toEqual(saved);
      const edited = '{ "presets": [{ "name": "login", "url": "https://qa.example.com/", "profileId": "default" }], }';
      writeFileSync(path, edited);
      expect(await loadSettings(path)).toEqual(DEFAULT_SETTINGS);
      expect(readFileSync(path, "utf8")).toBe(edited);
      await saveSettings(path, saved);
      await saveSettings(path, saved);
      expect(await loadSettings(path)).toEqual(saved);
      const kept = readdirSync(folder).filter((name) => name.startsWith("browser-settings.json.corrupt-"));
      expect(kept.map((name) => readFileSync(join(folder, name), "utf8"))).toEqual([edited]);
    } finally {
      rmSync(folder, { recursive: true, force: true });
    }
  });
});
