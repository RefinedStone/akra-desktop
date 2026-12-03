import { describe, expect, it } from "vitest";

import { parseAgentView } from "./agentView";

const full = {
  title: "배포 확인",
  parts: [
    { type: "text", markdown: "**dev** 에 올릴까요?" },
    { type: "table", columns: ["파일", "줄"], rows: [["a.ts", "+3"], ["b.ts", "-1"]] },
    { type: "list", items: ["첫째", "둘째"], ordered: true },
    { type: "fields", items: [{ label: "브랜치", value: "dev" }] },
    { type: "actions", items: [{ type: "reply", id: "approve", label: "올리기" }, { type: "open", label: "변경 보기", target: "akra:panel/review" }] },
  ],
};

describe("agent view (plan 36 §5.7)", () => {
  it("accepts every part kind and both actions", () => {
    expect(parseAgentView(full)).toBe(full);
    expect(parseAgentView({ parts: [{ type: "list", items: ["x"] }] })).not.toBeNull();
    expect(parseAgentView({ parts: [{ type: "table", columns: ["a"], rows: [] }] })).not.toBeNull();
  });

  it("refuses HTML, images, scripts and any key it does not know", () => {
    expect(parseAgentView({ parts: [{ type: "html", html: "<b>x</b>" }] })).toBeNull();
    expect(parseAgentView({ parts: [{ type: "image", src: "https://example.com/a.png" }] })).toBeNull();
    expect(parseAgentView({ parts: [{ type: "text", markdown: "x", html: "<script>alert(1)</script>" }] })).toBeNull();
    expect(parseAgentView({ ...full, script: "alert(1)" })).toBeNull();
    expect(parseAgentView({ parts: [{ type: "actions", items: [{ type: "reply", id: "a", label: "x", onClick: "alert(1)" }] }] })).toBeNull();
  });

  it("refuses malformed parts and actions", () => {
    expect(parseAgentView(null)).toBeNull();
    expect(parseAgentView({ parts: [] })).toBeNull();
    expect(parseAgentView({ parts: Array.from({ length: 33 }, () => ({ type: "text", markdown: "x" })) })).toBeNull();
    expect(parseAgentView({ parts: [{ type: "text", markdown: "" }] })).toBeNull();
    expect(parseAgentView({ parts: [{ type: "table", columns: ["a", "b"], rows: [["only one"]] }] })).toBeNull();
    expect(parseAgentView({ parts: [{ type: "list", items: [1] }] })).toBeNull();
    expect(parseAgentView({ parts: [{ type: "actions", items: [{ type: "reply", id: "a", label: "x" }, { type: "reply", id: "a", label: "y" }] }] })).toBeNull();
    expect(parseAgentView({ parts: [{ type: "actions", items: [{ type: "reply", id: "a b", label: "x" }] }] })).toBeNull();
    // 같은 id 는 다른 actions 부품에 있어도 안 된다: 답은 id 로만 구분된다.
    expect(parseAgentView({ parts: [
      { type: "actions", items: [{ type: "reply", id: "go", label: "진행" }] },
      { type: "actions", items: [{ type: "reply", id: "go", label: "중단" }] },
    ] })).toBeNull();
    expect(parseAgentView({ parts: [
      { type: "actions", items: [{ type: "reply", id: "go", label: "진행" }] },
      { type: "actions", items: [{ type: "reply", id: "stop", label: "중단" }] },
    ] })).not.toBeNull();
    expect(parseAgentView({ parts: [{ type: "actions", items: [{ type: "open", label: "x", target: "https://example.com" }] }] })).toBeNull();
    expect(parseAgentView({ parts: [{ type: "actions", items: [{ type: "run", label: "x" }] }] })).toBeNull();
  });
});
