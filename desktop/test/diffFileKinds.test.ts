import { describe, expect, it } from "vitest";
import { fileFromDiff } from "../src/renderer/conversation/diff";

const gitDiff = (text: string, truncated = false) => ({ kind: "gitDiff" as const, text, truncated });

describe("working tree file kinds", () => {
  it("names binary, submodule, mode-only, empty and truncated changes without selectable rows", () => {
    expect(fileFromDiff(gitDiff("diff --git a/i.bin b/i.bin\nindex 1..2 100644\nBinary files a/i.bin and b/i.bin differ\n"), "i.bin"))
      .toEqual({ diff: null, note: "바이너리 파일입니다." });
    expect(fileFromDiff({ kind: "binary" }, "i.bin").note).toBe("바이너리 파일입니다.");
    expect(fileFromDiff(gitDiff("diff --git a/mod b/mod\nindex 6db..ff5 160000\n--- a/mod\n+++ b/mod\n@@ -1 +1 @@\n" +
      "-Subproject commit 6db7c2c\n+Subproject commit ff54b55-dirty\n"), "mod"))
      .toEqual({ diff: null, note: "하위 모듈(submodule) 커밋 변경: 6db7c2c → ff54b55-dirty" });
    expect(fileFromDiff(gitDiff("diff --git a/mod b/mod\nnew file mode 160000\n--- /dev/null\n+++ b/mod\n@@ -0,0 +1 @@\n" +
      "+Subproject commit ff54b55\n"), "mod").note).toBe("하위 모듈(submodule) 커밋 변경: 없음 → ff54b55");
    expect(fileFromDiff(gitDiff("diff --git a/run.sh b/run.sh\nold mode 100644\nnew mode 100755\n"), "run.sh"))
      .toEqual({ diff: null, note: "파일 모드만 바뀌었습니다: 100644 → 100755" });
    expect(fileFromDiff(gitDiff(""), "same.ts")).toEqual({ diff: null, note: "이 비교 기준에는 변경이 없습니다." });
    expect(fileFromDiff({ kind: "content", text: "", truncated: false }, "empty.txt"))
      .toEqual({ diff: null, note: "빈 파일입니다. 표시할 줄이 없습니다." });
    const partial = fileFromDiff({ kind: "content", text: "a\nb", truncated: true }, "big.txt");
    expect(partial.diff?.lines).toHaveLength(2);
    expect(partial.note).toBe("부분 표시: 앞 1 MB 만 읽었습니다. 그 뒤의 변경은 보이지 않습니다.");
  });

  it("keeps a text file that only contains submodule-like lines", () => {
    const text = fileFromDiff(gitDiff("diff --git a/notes.txt b/notes.txt\nindex 1..2 100644\n--- a/notes.txt\n+++ b/notes.txt\n" +
      "@@ -1 +1 @@\n-Subproject commit a\n+Subproject commit b\n"), "notes.txt");
    expect([text.diff?.added, text.diff?.removed, text.note]).toEqual([1, 1, null]);
  });

  it("keeps the existing side of added and deleted files", () => {
    const deleted = fileFromDiff(gitDiff("diff --git a/gone.txt b/gone.txt\ndeleted file mode 100644\nindex 4..0\n" +
      "--- a/gone.txt\n+++ /dev/null\n@@ -1,2 +0,0 @@\n-a\n-b\n"), "gone.txt");
    expect([deleted.diff?.kind, deleted.diff?.removed, deleted.diff?.added, deleted.note]).toEqual(["delete", 2, 0, null]);
    const added = fileFromDiff({ kind: "content", text: "new\n", truncated: false }, "new.txt");
    expect([added.diff?.kind, added.diff?.added]).toEqual(["add", 1]);
  });
});
