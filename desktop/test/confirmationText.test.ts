// 사람의 확인 창은 커널이 보낸 값으로 화면의 말을 만든다 (plan 60 §4.3). 모르는 값이 있으면 만들지 않는다.
import { afterEach, describe, expect, it } from "vitest";

import { confirmationText } from "../src/main/confirmationText";
import { setLanguage } from "../src/shared/i18n";
import type { IssueConfirmationText } from "../src/shared/kernel-protocol/generated";

afterEach(() => setLanguage("ko"));

const own = (value: IssueConfirmationText) => confirmationText(value);
const decision: Extract<IssueConfirmationText, { kind: "decision" }> = {
  kind: "decision",
  question: { text: "Sent question", code: "delivery_question" }, label: { text: "Sent label", code: "deliver" }, effect: { text: "에이전트가 쓴 효과", code: null },
  delivery: { base_commit_sha: "aaa", source_commit_sha: "bbb", changed_files: 2, changed_lines: null, reasons: ["protected_path", "binary_diff"] },
  criteria: [{ id: "c-1", scenario: "검색이 된다", channel: "http", essential: true }, { id: "c-2", scenario: "차이가 없다", channel: "command", essential: false, verification_recipe: "git_diff_check_v1" }],
};

describe("the text of a confirmation", () => {
  it("shows the fixed range and every criterion of a decision", () => {
    expect(own(decision)).toEqual({
      message: "이 변경 결과를 제출할까요?", confirm_label: "이 범위 제출 승인",
      detail: ["선택: 이 범위 제출 승인", "효과: 에이전트가 쓴 효과", "", "기준 커밋: aaa", "전달 커밋: bbb", "변경 파일: 2", "변경 줄: 바이너리 변경을 포함하여 확정할 수 없음",
        "검토 사유: 보호 경로 변경, 바이너리 변경", "", "작업 완료 기준 (시작 시 최초 작업에 고정):", "", "[c-1] 검색이 된다", "채널: HTTP / 필수: 예 / 호스트 검증: 지정하지 않음", "",
        "[c-2] 차이가 없다", "채널: 명령 / 필수: 아니오 / 호스트 검증: Git diff 공백·충돌 표시 검사"].join("\n"),
    });
  });

  it("says what a higher level permits", () => {
    const detail = (to: "propose" | "gated" | "auto") => own({ kind: "autonomy", from: "observe", to, cap: "auto" })!.detail;
    expect(detail("propose")).toBe("현재: Observe\n변경 후: Propose\n사용자 정책 상한: Auto\n진행 중인 작업의 기존 허가를 회수하고 현재 정책으로 다시 판정합니다.");
    expect(detail("gated")).toContain("\nGated를 켜면");
    expect(detail("auto")).toContain("Auto 선택만으로 자동 통합이 켜지지는 않습니다.");
  });

  it("names the default collection, the binding, the request and the waived criterion", () => {
    expect(own({ kind: "mode", from: null, to: "off" })).toEqual({ message: "이슈 관찰을 끌까요?", detail: "현재: 기본 관찰\n변경 후: 꺼짐", confirm_label: "관찰 끄기" });
    expect(own({ kind: "binding_resume", binding_id: "origin", level: "propose" })?.detail).toContain("바인딩: origin\n현재 자율 수준: Propose\n");
    expect(own({ kind: "comment_request", issue_id: "I_1", comment_id: "9", author_id: "U_1", request: "release" })?.detail).toBe("이슈: I_1\n댓글: 9\n작성자: U_1\n요청: Release");
    expect(own({ kind: "criterion_waiver", task_title: "검색", criterion_id: "c-1", acceptance_revision: 3, reason: "{task} 때문" })?.detail).toContain("작업: 검색\n기준: c-1\n완료 기준 판: 3\n사유: {task} 때문\n\n이 면제는");
  });

  it("uses the language of the screen", () => {
    setLanguage("en");
    expect(own({ kind: "mode", from: "off", to: "observe" })).toEqual({ message: "Turn on issue observation?", detail: "Current: Off\nNew: Observe", confirm_label: "Turn on observation" });
  });

  it("gives up when a value is not known, so the whole text of the kernel is asked", () => {
    const wrong: unknown[] = [
      undefined, "text", { kind: "from_a_newer_gateway" }, { kind: "mode", from: null, to: "observe", warning: "new" }, { kind: "autonomy", from: "off", to: "from_a_newer_gateway", cap: "auto" },
      { ...decision, delivery: { ...decision.delivery, reasons: ["from_a_newer_gateway"] } }, { ...decision, criteria: [{ ...decision.criteria[0], warning: "new" }] },
      { ...decision, question: { text: "Sent", code: null, warning: "new" } }, { kind: "mode", to: "observe" }, { ...decision, delivery: { reasons: [] } },
    ];
    expect(wrong.map(confirmationText)).toEqual(wrong.map(() => undefined));
  });

  it("gives up when a value has the wrong shape", () => {
    const wrong: unknown[] = [
      { ...decision, criteria: [{ ...decision.criteria[0], essential: "false" }] }, { ...decision, criteria: { length: 0 } }, { ...decision, delivery: [] },
      { ...decision, delivery: { ...decision.delivery, changed_files: "2" } }, { ...decision, delivery: { ...decision.delivery, changed_lines: -1 } },
      { ...decision, delivery: { ...decision.delivery, reasons: "binary_diff" } }, { ...decision, label: { text: null, code: null } }, { ...decision, effect: "text" },
      { kind: "criterion_waiver", task_title: "검색", criterion_id: "c-1", acceptance_revision: 1.5, reason: "까닭" }, { kind: "binding_resume", binding_id: null, level: "auto" },
      { kind: "mode", from: "", to: "observe" }, { kind: ["mode"], from: null, to: "observe" },
    ];
    expect(wrong.map(confirmationText)).toEqual(wrong.map(() => undefined));
  });

  it.each(["ko", "en"] as const)("shows only the sentence of an unknown code as it was sent (%s)", (language) => {
    setLanguage(language);
    const shown = confirmationText({ ...decision, question: { text: "Sent question", code: "from_a_newer_gateway" } })!;
    expect(shown.message).toBe("Sent question");
    expect(shown.confirm_label).toBe(own(decision)!.confirm_label);
    expect(shown.detail).toBe(own(decision)!.detail);
  });
});
