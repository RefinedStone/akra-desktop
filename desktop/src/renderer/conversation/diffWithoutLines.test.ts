import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { expect, it } from "vitest";

import { parseGitDiff } from "./diff";
import { DiffFileList } from "./DiffView";

it("says why a changed file has no lines", () => {
  const files = parseGitDiff([
    "diff --git a/a.bin b/a.bin", "index 1..2 100644", "Binary files a/a.bin and b/a.bin differ",
    "diff --git a/old.ts b/new.ts", "similarity index 100%", "rename from old.ts", "rename to new.ts",
    "diff --git a/empty.txt b/empty.txt", "new file mode 100644", "index 0..1",
    "diff --git a/run.sh b/run.sh", "old mode 100644", "new mode 100755", "",
  ].join("\n"));
  const shown = files.map((file) => renderToStaticMarkup(createElement(DiffFileList, { files: [file], defaultOpen: true })).match(/diff-hint">([^<]*)/)?.[1]);
  expect(shown).toEqual(["바이너리 파일입니다.", "이름만 바뀌었습니다.", "빈 파일입니다.", "줄 단위 변경이 없습니다 (파일 모드만 바뀐 변경 등)."]);
});
