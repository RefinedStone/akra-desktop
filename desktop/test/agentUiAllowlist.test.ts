// data-agent-* 는 허용 목록의 소스 파일에만 있을 수 있다 (plan 36 §5.3). 목록 밖에 속성을 넣으면 이 시험이 실패한다.
import { readdirSync, readFileSync } from "node:fs";
import { join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const desktop = fileURLToPath(new URL("../", import.meta.url));
const MARKER = "data-agent-";
const allowlist = JSON.parse(readFileSync(join(desktop, "src/renderer/agentUi/allowlist.json"), "utf8")) as { files: Record<string, unknown> };
/** 계약 자체(수집기)와 시험은 속성 이름을 글로 가진다. */
const CONTRACT_FILES = new Set(["src/renderer/agentUi/collector.ts"]);
/** 승인, 확인, 권한, 정책, 민감 입력 경로, 확장 패널은 목록에 넣지 못한다 (plan 36 §5.3 조건 4, 5). */
const NEVER = [
  "src/renderer/conversation/ApprovalPrompt.tsx",
  "src/renderer/conversation/McpWriteApprovals.tsx",
  "src/renderer/conversation/ServerRequestForms.tsx",
  "src/renderer/conversation/NextTurnSettings.tsx",
  "src/renderer/kernel/IssueDecisionCards.tsx",
  "src/renderer/kernel/TaskCriterionWaiverView.tsx",
  "src/renderer/work/IssueDraftPanel.tsx",
];
const NEVER_PREFIXES = ["src/renderer/extensions/", "src/renderer/vaultRestore/"];

function sourceFiles(directory: string): string[] {
  return readdirSync(directory, { withFileTypes: true }).flatMap((entry) => {
    const path = join(directory, entry.name);
    if (entry.isDirectory()) return sourceFiles(path);
    return /\.(tsx?|html)$/.test(entry.name) ? [relative(desktop, path).replaceAll("\\", "/")] : [];
  });
}

const allowed = Object.keys(allowlist.files);
const marked = sourceFiles(join(desktop, "src")).filter((file) => !/\.test\.tsx?$/.test(file) && !CONTRACT_FILES.has(file))
  .filter((file) => readFileSync(join(desktop, file), "utf8").includes(MARKER));

describe("data-agent-* allowlist (plan 36 §5.3)", () => {
  it("puts data-agent-* only in listed source files", () => {
    expect(marked.filter((file) => !allowed.includes(file))).toEqual([]);
  });

  it("lists only files that still carry the attributes", () => {
    expect(allowed.filter((file) => !marked.includes(file))).toEqual([]);
  });

  it("never lists approval, policy, credential, sensitive input, or extension screens", () => {
    expect(allowed.filter((file) => NEVER.includes(file) || NEVER_PREFIXES.some((prefix) => file.startsWith(prefix)))).toEqual([]);
  });

  it("records the reason for each listed file", () => {
    expect(Object.entries(allowlist.files).filter(([, reason]) => typeof reason !== "string" || reason.trim().length < 10)).toEqual([]);
  });
});
