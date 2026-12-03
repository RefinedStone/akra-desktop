import { describe, expect, it } from "vitest";
import { type AkraReference, formatAkraReference, parseAkraReference } from "./akraReference";

describe("akra: references", () => {
  it.each<[string, AkraReference]>([
    ["akra:panel/review", { kind: "panel", id: "review" }],
    ["akra:panel/akra.tech-blog", { kind: "panel", id: "akra.tech-blog" }],
    ["akra:review?path=src/lib.rs&line=42", { kind: "review", path: "src/lib.rs", line: 42 }],
    ["akra:review?path=docs%2Fa%20b%2Bc.md", { kind: "review", path: "docs/a b+c.md" }],
    ["akra:commit/0123abc", { kind: "commit", sha: "0123abc" }],
    ["akra:task/task-2", { kind: "task", id: "task-2" }],
    ["akra:thread/01a1abfb-8f0a-7581-a8e4-c2953347f470", { kind: "thread", id: "01a1abfb-8f0a-7581-a8e4-c2953347f470" }],
  ])("parses %s and formats it back", (href, reference) => {
    expect(parseAkraReference(href)).toEqual(reference);
    expect(parseAkraReference(formatAkraReference(reference))).toEqual(reference);
  });

  it.each([
    "akra:", "akra:panel", "akra:panel/", "akra:panel/Review", "akra:panel/../x", "akra:unknown/x",
    "akra:commit/0123ab", "akra:commit/XYZ1234", "akra:commit/0123abc/extra",
    "akra:task/", "akra:task/a b", "akra:thread/a/b",
    "akra:review?", "akra:review?line=3", "akra:review?path=/etc/passwd", "akra:review?path=a/../b",
    "akra:review?path=a%5Cb", "akra:review?path=a&path=b", "akra:review?path=a&line=0", "akra:review?path=a&line=1.5",
    "akra:review?path=a&extra=1", "akra-storage:abc", "https://example.com", `akra:task/${"a".repeat(3000)}`,
  ])("rejects %s", (href) => {
    expect(parseAkraReference(href)).toBeNull();
  });
});
