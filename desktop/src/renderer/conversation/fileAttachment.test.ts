import { afterEach, expect, it, vi } from "vitest";
import { captureSelection, checkBundle, fileMessage, parseFileMessage } from "./fileAttachment";
import { saveDraft, storedDraftRecords } from "../session/draftStorage";
import type { GitFileDiff } from "../../shared/bridge";

const target = { hostId: "local", worktree: "/work/project", threadId: "thread" };
const source = (text: string): GitFileDiff => ({ kind: "content", truncated: false, text,
  snapshot: { source: "worktree_file", snapshotId: "snapshot", headOid: "commit", originalPath: null,
    contentStatus: "complete", path: "file.txt", worktreeId: target.worktree, repositoryId: "repo" } });
const capture = (text: string, endLine = 1) => captureSelection(source(text), { startLine: 1, endLine },
  { target, turnId: null, manifestId: "manifest", draftRevision: 1 });
afterEach(() => vi.unstubAllGlobals());

it("rejects a multibyte selection or cumulative content over the byte budget without shortening it", async () => {
  await expect(capture("가".repeat(5600))).rejects.toThrow();
  const item = await capture("가".repeat(5200));
  expect(() => checkBundle([item, item, item, item])).toThrow();
  expect(() => checkBundle([item, item, item, { ...item, included: false }])).not.toThrow();
});

it("rejects an oversized physical range even when every line is only a newline", async () => {
  await expect(capture("\n".repeat(101), 101)).rejects.toThrow();
});

it("preserves the last saved version on oversize edits or quota refusal after legacy migration", async () => {
  const data = new Map([["akra.drafts", JSON.stringify({ thread: "original" })]]);
  let full = false;
  vi.stubGlobal("window", { localStorage: {
    get length() { return data.size; }, key: (i: number) => [...data.keys()][i] ?? null,
    getItem: (k: string) => data.get(k) ?? null, removeItem: (k: string) => data.delete(k),
    setItem(k: string, v: string) { if (full) throw new DOMException("full", "QuotaExceededError"); data.set(k, v); },
  } });
  expect(storedDraftRecords()[0]?.text).toBe("original");
  const item = await capture("saved\n");
  expect(saveDraft("thread", "updated", [item])).toBe(true);
  expect(saveDraft("thread", "x".repeat(20_001))).toBe(false);
  full = true;
  expect(saveDraft("thread", "not saved")).toBe(false);
  expect(storedDraftRecords()).toMatchObject([{ key: "thread", text: "updated", attachments: [item] }]);
});

it("adds the viewing location only when the chip is on and keeps the file-only wire unchanged", async () => {
  const commit = { kind: "commit", cwd: "/repo", commit: "a".repeat(40) } as const;
  expect(fileMessage("look", [])).toBe("look");
  expect(JSON.parse(fileMessage("look", [], commit))).toEqual({ instruction: "look", viewing: commit });
  const item = await capture("line\n");
  const filesOnly = JSON.parse(fileMessage("look", [item]));
  expect(Object.keys(filesOnly)).toEqual(["instruction", "quotedContext"]);
  const both = JSON.parse(fileMessage("look", [item], commit));
  expect(both.quotedContext).toEqual(filesOnly.quotedContext);
  expect(both.viewing).toEqual(commit);
});

it("reads back only the messages that it wrote", async () => {
  const commit = { kind: "commit", cwd: "/repo", commit: "a".repeat(40) } as const;
  const item = await capture("line\n");
  expect(parseFileMessage(fileMessage("look", [item]))).toMatchObject({ instruction: "look", quotedContext: [{ filePath: "file.txt", startLine: 1 }], viewing: null });
  expect(parseFileMessage(fileMessage("look", [], commit))).toEqual({ instruction: "look", quotedContext: [], viewing: commit });
  const written = (value: unknown) => parseFileMessage(JSON.stringify(value, null, 2));
  for (const value of [{ instruction: "mine" }, { instruction: "mine", steps: [] }, { instruction: "mine", quotedContext: ["x"] }, { instruction: 1, viewing: commit }, { name: "mine" }]) {
    expect(written(value)).toBeNull();
  }
  expect(parseFileMessage("look")).toBeNull();
  expect(parseFileMessage('{\n  "instruction": broken')).toBeNull();
});
