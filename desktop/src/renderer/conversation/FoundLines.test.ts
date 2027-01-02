import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { expect, it } from "vitest";

import { FoundLines } from "./FoundLines";

it("says that only a part was searched, also without a match", () => {
  const draw = (lines: Parameters<typeof FoundLines>[0]["lines"], truncated: boolean) =>
    renderToStaticMarkup(createElement(FoundLines, { lines, at: -1, query: "needle", truncated, error: null, onPick: () => undefined }));
  const line = { path: "a/b.txt", side: "new", line: 3, text: "a needle" } as const;
  expect(draw([], false)).toBe("");
  expect(draw([], true)).toContain("일부에서만 찾았습니다");
  expect(draw([line], true)).toContain("일부에서만 찾았습니다");
  expect(draw([line], false)).not.toContain("일부에서만");
});
