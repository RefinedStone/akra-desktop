// 커널이 보낸 code 로 화면의 글을 고른다 (plan 60 §4.3). 빠진 code 는 tsc 가 막는다 (`shared/i18n/ko/kernelText.ts`).
import { afterEach, expect, it } from "vitest";

import { actionReasonText, autonomyReasonText, issueReasonText, recoveryText, timelineText, triageReasonText } from "../src/renderer/kernel/kernelText";
import type { IssueListReason, IssueTriageReasonState } from "../src/renderer/kernel/protocol";
import { setLanguage } from "../src/shared/i18n";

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
