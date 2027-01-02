// 커널이 보낸 code 로 화면의 글을 고른다 (plan 60 §4.3). 빠진 code 는 tsc 가 막는다 (`shared/i18n/ko/kernelText.ts`).
import { readFileSync } from "node:fs";
import { join } from "node:path";

import { afterEach, expect, it } from "vitest";

import { actionReasonText, autonomyReasonText, decisionText, issueReasonText, policyProblemText, policySettingText, recoveryText, timelineText, triageReasonText } from "../src/renderer/kernel/kernelText";
import type { IssueListReason, IssueTriageReasonState } from "../src/renderer/kernel/protocol";
import { expectedGateText, readinessReasonText } from "../src/renderer/work/issueDraft";
import { setLanguage } from "../src/shared/i18n";
import { kernelText as english } from "../src/shared/i18n/en/kernelText";
import { kernelText } from "../src/shared/i18n/ko/kernelText";

afterEach(() => setLanguage("ko"));

const budget: IssueTriageReasonState = { code: "budget_exhausted", summary: "sent", next_summary: "sent next", next: [] };

it("shows the reason of the list in the language of the screen", () => {
  const reasons: IssueListReason[] = [
    { code: "held", summary: "sent" }, { code: "workflow", summary: "sent", work_state: "failed" }, { code: "triage", summary: "sent", triage_code: "mode_off" },
  ];
  expect(reasons.map(issueReasonText)).toEqual(["작업이 보류되어 있습니다.", "작업이 실패한 상태입니다.", "유효 자동화 수준이 꺼져 있습니다."]);
  setLanguage("en");
  expect(reasons.map(issueReasonText)).toEqual(["The work is on hold.", "The work failed.", "The effective automation level is off."]);
});

it("names the limits that are used up, and tells them from a limit of 0", () => {
  const used = { ...budget, exhausted_limits: ["running", "attempts"] } satisfies IssueTriageReasonState;
  expect(triageReasonText(used).summary).toBe("동시 작업·이슈별 시도 한도에 도달해 작업 시작을 기다립니다.");
  expect(triageReasonText({ ...budget, exhausted_limits: [] }).summary).toBe("예산 상한이 0이어서 자동 시작할 수 없습니다.");
  setLanguage("en");
  expect(triageReasonText(used).summary).toBe("The work waits to start, because a limit is reached: concurrent work, attempts per issue.");
});

it("shows the sent text when the Gateway is older or newer than this app", () => {
  expect(triageReasonText(budget)).toEqual({ summary: "sent", next: "sent next" });
  expect(triageReasonText({ ...budget, code: "from_a_newer_gateway" as "high_risk", exhausted_limits: ["running"] })).toEqual({ summary: "sent", next: "sent next" });
  // 옛 Gateway 의 `stale` 은 이슈가 바뀐 것과 판정의 근거가 바뀐 것을 함께 뜻했다.
  expect(["workflow", "triage", "stale", "from_a_newer_gateway"].map((code) => issueReasonText({ code: code as "workflow", summary: "sent" }))).toEqual(["sent", "sent", "sent", "sent"]);
});

it("adds the separate counts to a record of an execution", () => {
  const record = { sequence: 1, recorded_at: "", kind: "issue_execution_progressed", summary: "sent", code: "in_review", attempts: { execution: 2, verification: 7, publication: 99 } } as const;
  expect(timelineText(record)).toBe("PR 검증을 진행 중입니다. 실행 2회 · 검증 7회");
  expect(timelineText({ ...record, code: undefined })).toBe("sent");
  setLanguage("en");
  expect(timelineText(record)).toBe("The PR verification is in progress. Runs: 2 · Verifications: 7");
});

it("says why the last run ended before it says that all attempts are used", () => {
  const recovery = { reason: "attempts_exhausted", summary: "sent", next_summary: "sent next", requires_human: true } as const;
  const run = (terminal_class: "rework_needed" | null) => recoveryText({ recovery, terminal_class });
  expect(run("rework_needed")?.summary).toBe("PR 검증에서 보완할 내용이 확인되었습니다. 허용된 실행 횟수를 모두 사용했습니다.");
  expect(run(null)?.next).toBe("작업 결과를 확인하고 직접 맡기 또는 취소를 선택해 주세요.");
  for (const language of ["ko", "en"] as const) {
    setLanguage(language);
    expect(run("from_a_newer_gateway" as "rework_needed")).toEqual({ summary: "sent", next: "sent next" });
  }
});

it("explains why an action is off", () => {
  expect(actionReasonText({ command: "hold_issue", enabled: false, reason: "sent", reason_code: "already_held" })).toBe("이미 보류 중입니다.");
  expect(actionReasonText({ command: "hold_issue", enabled: false, reason: "sent" })).toBe("sent");
  const auto = { level: "auto", enabled: false, requires_confirmation: false, reason: "sent" } as const;
  expect(autonomyReasonText({ ...auto, reason_code: "jira_limit" })).not.toBe("sent");
  expect(autonomyReasonText({ ...auto, reason_code: "from_a_newer_gateway" as "jira_limit" })).toBe("sent");
});

it("translates a decision of the kernel, and keeps the question of an agent as it was written", () => {
  expect([decisionText("Sent", "start_question"), decisionText("어느 저장소에 넣을까요?", undefined)]).toEqual(["이 이슈 작업을 시작할까요?", "어느 저장소에 넣을까요?"]);
  expect(decisionText("Sent", "from_a_newer_gateway" as "start")).toBe("Sent");
});

/** 전송 형식에 목록이 없는 code 는 커널의 파일에서 읽어 표와 맞춘다. */
const service = (path: string) => readFileSync(join(import.meta.dirname, "../../crates/services/src/application/service", path), "utf8");
const codesOf = (prefix: string) => Object.keys(kernelText).filter((key) => key.startsWith(`${prefix}.`)).map((key) => key.slice(prefix.length + 1)).sort();
const found = (text: string, pattern: RegExp) => [...new Set([...text.matchAll(pattern)].map(([, code]) => code!))].sort();

it("has a text for each policy setting and each reason that the kernel names", () => {
  const settings = found(service("issue_automation_policy/inspection/settings.rs"), /settings\.add\(\s*"([^"]+)"/g);
  expect(settings).toContain("budget.max_running");
  expect(codesOf("policySetting")).toEqual(settings);
  const problems = service("issue_automation_policy/inspection.rs").split("let summary = match error.reason")[1]!.split("};")[0]!;
  // 글이 따로 없는 code 의 일반 글이다. 이 글이 다르면 화면은 새 이유로 본다.
  expect(service("issue_automation_policy/inspection.rs")).toContain(`"${english["policyProblem.other"]}"`);
  expect(service("issue_draft/readiness.rs")).toContain(`"${english["readinessReason.other"]}"`);
  expect(codesOf("policyProblem")).toEqual([...found(problems, /"(\w+)" =>/g), "other"].sort());
  const reasons = service("issue_draft/readiness.rs").split("fn reason_summary")[1]!;
  expect(codesOf("readinessReason")).toEqual([...found(reasons, /"(\w+)" =>/g), "other"].sort());
});

it("names a gate setting from its level, risk and gate", () => {
  const gate = { key: "gates.gated.high.spec", label: "sent" };
  expect(policySettingText(gate)).toBe("반자동 · 높음 · 명세 관문");
  setLanguage("en");
  expect([gate, { ...gate, key: "gates.gated.high.from_a_newer_gateway" }, { ...gate, key: "from.a_newer_gateway" }].map(policySettingText)).toEqual(["Gated · High · Specification gate", "sent", "sent"]);
});

it("tells a policy file that cannot be read from a wrong value", () => {
  const problem = { scope: "user", field: "policy", reason: "source_unavailable", summary: "sent", next_summary: "sent next", file_scopes: ["user"] } as const;
  const text = (change: object) => policyProblemText({ ...problem, file_scopes: ["user"], ...change });
  expect(text({}).next).toBe("사용자 자동화 정책의 위치와 파일 접근 조건을 확인한 뒤 다시 불러오세요.");
  expect(text({ reason: "from_a_newer_gateway" })).toEqual({ summary: "sent", next: "sent next" });
  expect(text({ reason: "out_of_range", summary: english["policyProblem.other"] })).toEqual({ summary: "자동화 정책 값이 지원하는 형식이나 제한을 만족하지 않습니다.", next: "사용자 자동화 정책 파일의 해당 설정을 수정한 뒤 다시 불러오세요." });
});

it("says that the close gate is off, also when only an older Gateway knows it", () => {
  const close = { gate: "close", action: "human", summary: "sent", actionSummary: "sent off" } as const;
  expect(expectedGateText({ ...close, off: true })).toEqual({ gate: "이슈 닫기", action: "닫기 꺼짐" });
  expect(expectedGateText({ ...close, off: false }).action).toBe("사람 확인");
  expect(expectedGateText(close).action).toBe("sent off");
  expect(readinessReasonText({ code: "issue_closed", summary: english["readinessReason.other"] })).toBe("게시 후 현재 이슈의 조건을 다시 확인해야 합니다.");
  expect(readinessReasonText({ code: "from_a_newer_gateway", summary: "sent" })).toBe("sent");
  setLanguage("en");
  expect(expectedGateText({ ...close, off: true })).toEqual({ gate: "Close issue", action: "Close is off" });
  expect(readinessReasonText({ code: "from_a_newer_gateway", summary: "sent" })).toBe("sent");
});
