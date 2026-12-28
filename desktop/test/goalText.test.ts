// 목표의 글은 커널의 표와 짝이 맞고, 목표를 읽는 자리에서 화면의 말이 된다 (plan 60 §4.3).
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";

import { afterEach, describe, expect, it } from "vitest";

import { JsonRpcError } from "../src/renderer/rpc/jsonRpcClient";
import { goalError, goalText } from "../src/renderer/session/goalText";
import { parseGoalSnapshot } from "../src/renderer/session/goalSnapshot";
import { setLanguage } from "../src/shared/i18n";
import { goalText as english } from "../src/shared/i18n/en/goalText";
import { goalText as korean } from "../src/shared/i18n/ko/goalText";

const ROOT = join(import.meta.dirname, "../..");
const read = (path: string) => readFileSync(join(ROOT, path), "utf8");
const table = read("crates/domain/src/domain/goal/text.rs");
const snake = (name: string) => name.replace(/(?<!^)(?=[A-Z])/g, "_").toLowerCase();
const rows = (pattern: RegExp) => Object.fromEntries([...table.matchAll(pattern)].map(([, name, text]) => [`goalText.${snake(name!)}`, text]));
const slots = (texts: Record<string, string>) => Object.fromEntries(Object.entries(texts).map(([key, text]) => [key, text.replace(/\{[ab]\}/g, "{}")]));

/** 목표의 표에 없는 까닭이 있는 한국어 글이다. 새 글은 표에 더하거나 여기에 까닭과 함께 더한다. */
const NOT_SHOWN = [
  // AI 에게 보내는 지시와 그 조각이다.
  "직전 계획은 승인할 수 없었다", "실패한 조건만 보완", "확인된 지점부터 남은 일만 이어가기", "현재 단계만 수행", "lastStep이 true", "blocked가 현재 단계에만", "upcoming이 빈 배열",
  "done이면 더 적합한", "별도 허가 없이 외부 게시", "coordinatorAdvice는", "사용자 결정이 필요하면 {{", "}}이다.", "사람만 확인할 수 있는 기준은", "]}}]", "미충족 기준만 보완하세요.", "이어서 진행하겠습니다.",
  "changes-only 기준은 바꿔도 되는 경로다", "changes-only:경로,경로 기준 하나로 쓴다", "이미 위임됐다. 승인 재확인만을",
  // GitHub 에 게시할 내용이다. 화면에 보이는 부분은 L4c 에서 옮긴다.
  "Akra 실행 계획 · ", "이슈와 상하위·선행 관계를 등록합니다.", "본문 유지",
  // 상수로 만든 글이다. 만들어진 글은 표에 있다.
  "{GOAL_IDENTITY} · 미전송",
  // 다른 글의 값이다.
  "(이전 트리 {tree})", "기존 대화 이어가기", "재시작 후 요청 조회", "작업에 연결된 도구 관측", "도구 승인 확인", "실행 종료 확인",
];

afterEach(() => setLanguage("ko"));

describe("the texts of a goal", () => {
  it("has the stored Korean and the English of the kernel", () => {
    const stored = rows(/Self::(\w+) => (?:\{\s*)?"(.*)"/g);
    expect(Object.keys(stored).length).toBeGreaterThan(300);
    expect(slots(korean)).toEqual(stored);
    expect(slots(english)).toEqual(rows(/^ {8}(\w+) => "(.*)",/gm));
  });

  it("has every Korean text that the goal services write", () => {
    const folder = "crates/services/src/application/service/goals";
    const domain = "crates/domain/src/domain/goal";
    const files = [
      `${folder}.rs`, `${domain}.rs`, "crates/ports/src/application/port/outbound/goal_port.rs",
      // 실행 host 의 오류와 저장소를 열지 못한 오류도 목표 요청의 답이 된다.
      "crates/outbound/src/adapter/outbound/chatgpt_shim/host/goals.rs", "crates/outbound/src/adapter/outbound/chatgpt_shim/admission/capacity.rs", "crates/outbound/src/adapter/outbound/github/goal_publish.rs", "crates/outbound/src/adapter/outbound/chatgpt_shim/turn.rs", "src/composition/chatgpt_shim.rs",
      ...[folder, domain].flatMap((path) => readdirSync(join(ROOT, path)).filter((name) => /\.rs$/.test(name) && !/^(tests|text)\.rs$/.test(name)).map((name) => `${path}/${name}`)),
    ];
    const known = new Set(Object.values(slots(korean)));
    const missing = files.flatMap((path) => {
      const code = read(path).split(/\n#\[cfg\(test\)\]\s*\nmod /)[0]!.replace(/r#"[\s\S]*?"#/g, "").replace(/^\s*\/\/.*$/gm, "");
      return [...code.matchAll(/"((?:[^"\\]|\\.)*)"/g)].map(([, text]) => text!)
        .filter((text) => /[가-힣]/.test(text) && text !== "없음" && !known.has(text.replace(/\{[a-z_:]*\}/g, "{}")) && !NOT_SHOWN.some((each) => text.includes(each))).map((text) => `${path}: ${text}`);
    });
    expect(missing).toEqual([]);
  });

  it("shows a text in the language of the screen, with its values", () => {
    const attempt = { code: "attempt_saved", values: [{ text: "3" }, { text: "chatgpt-poc · 모델" }] };
    const refused = { code: "plan_refused", values: [{ text: "Sent reason", code: "plan_duplicate_id" }] };
    expect(goalText("sent", attempt)).toBe("시도 3 · chatgpt-poc · 모델 · 전송 의도 저장");
    expect(goalText("sent", refused)).toBe("계획을 승인할 수 없음 · 다시 작성 1회 요청 · 중복된 단계 ID입니다.");
    setLanguage("en");
    expect(goalText("sent", refused)).toBe("The plan cannot be approved · Requested one new version · A step ID is used two times.");
  });

  it("shows the sent text of an older or newer Gateway", () => {
    for (const own of [undefined, null, {}, { code: 1 }, { code: "from_a_newer_gateway", values: [{ text: "x" }] }]) expect(goalText("sent", own)).toBe("sent");
    expect(goalText("sent", { code: "plan_refused", values: [{ text: "Sent reason", code: "from_a_newer_gateway" }] })).toContain("Sent reason");
  });

  it("reads the reason and the records of a goal, and leaves the words of the person", () => {
    const goal = {
      id: "goal-1", revision: 1, threadId: "thread-1", goal: "사용자 취소", phase: "paused", backend: "chatgpt-poc", host: "local", tasks: [], index: 0, resumes: 0, calls: 0,
      available: true, startedAt: 1, progressAt: 1, reason: "Sent reason", reasonText: { code: "paused_by_user" }, hostText: { code: "no_tool_host" }, planChangeReason: "순서를 바꿈",
      events: [{ at: 1, message: "Sent record", messageText: { code: "goal_added" } }, { at: 2, message: "옛 기록" }],
    };
    const [shown] = parseGoalSnapshot({ goals: [goal] }).goals;
    expect(shown).toMatchObject({ goal: "사용자 취소", host: "도구 없음", reason: "사용자 일시정지 · 진행 중 요청은 유지", planChangeReason: "순서를 바꿈", events: [{ message: "목표 등록" }, { message: "옛 기록" }] });
    expect(shown).not.toHaveProperty("reasonText");
  });

  it("shows the error of a goal request and keeps the others", () => {
    const refused = goalError(new JsonRpcError(-32602, "Sent error", { goalText: { code: "goal_not_found" } }));
    expect(refused).toBeInstanceOf(JsonRpcError);
    expect(refused).toMatchObject({ code: -32602, message: "목표를 찾을 수 없습니다." });
    const other = new JsonRpcError(-32602, "other");
    expect(goalError(other)).toBe(other);
    expect(goalError("closed")).toBe("closed");
  });
});
