import { afterEach, expect, it, vi } from "vitest";
import type { DraftTarget, FileAttachment } from "./fileAttachment";

afterEach(() => vi.unstubAllGlobals());

const target: DraftTarget = { hostId: "host", worktree: "/work", threadId: "thread" };
const manifestId = "a".repeat(64);
const item = { attachmentId: "note", included: true, origin: target, filePath: "a.ts", sourceKind: "index_worktree", side: "new", startLine: 2, endLine: 2,
  snapshotId: "chosen", manifestId, selected: "same\n", staleReason: null, useOriginal: false } as unknown as FileAttachment;

it("asks only when the chosen code is not in its place any more", async () => {
  let snapshotId = "chosen", text = "same\n", documents = manifestId, current = true;
  vi.stubGlobal("window", { localStorage: { getItem: () => null, setItem: () => undefined }, matchMedia: () => ({ matches: false }), akra: {
    gitFileDiff: async () => ({ kind: "gitDiff", text: "", truncated: false, snapshot: { snapshotId, source: "index_worktree" } }),
    gitDiffContext: async () => ({ status: "available", text, current }),
  } });
  const { COPIED_SELECTION, reviewFiles, staleText } = await import("./attachmentSource");
  const request = async <T,>() => ({ manifest: { id: documents, entries: [] }, unverifiedCount: 0, changed: false }) as T;
  const reason = async (file: FileAttachment, to = target) => {
    const stale = (await reviewFiles(request, [file], to))[0]!.staleReason;
    return stale && staleText(stale);
  };

  expect(await reason(item)).toBeNull();
  // 스테이지나 커밋은 판만 바꾼다.
  snapshotId = "staged";
  expect(await reason(item)).toBeNull();
  // 비교하는 사이에 파일이 또 바뀌었다.
  current = false;
  expect(await reason(item)).toBe("고른 뒤에 이 자리의 코드가 바뀌었습니다.");
  current = true;
  // 지운 줄은 옛 코드가 그대로여도 묻는다.
  expect(await reason({ ...item, side: "old" })).toBe("고른 뒤에 이 자리의 코드가 바뀌었습니다.");
  expect(await reason(item, { ...target, threadId: "other" })).toBe(COPIED_SELECTION);
  text = "edited\n";
  expect(await reason(item)).toBe("고른 뒤에 이 자리의 코드가 바뀌었습니다.");
  text = "same\n"; documents = "b".repeat(64);
  expect(await reason(item)).toBe("고른 뒤에 이 파일과 이어진 문서가 바뀌었습니다.");

  // 동의한 뒤에 다시 바뀌면 다시 묻는다.
  text = "edited\n"; documents = manifestId;
  const agreed = { ...(await reviewFiles(request, [item], target))[0]!, useOriginal: true };
  expect((await reviewFiles(request, [agreed], target))[0]).toBe(agreed);
  snapshotId = "edited again";
  expect((await reviewFiles(request, [agreed], target))[0]!.useOriginal).toBe(false);
});
