// 기획 문서의 화면 규칙과 승인 조건이다 (plan 44 §5.7, Q-44-2, Q-44-5, Q-44-6): 절 제목만으로는 통과하지 않는다.
import { describe, expect, it } from "vitest";

// @ts-expect-error -- plain ESM script without type declarations
import { checkPlanText, checkScreens, isCheckedPlan, MAX_SCREEN_BYTES, planNumber } from "../scripts/check-plan-screens.mjs";

const FOLDER = "desktop/scenarios/45-sample";
/** 저장소의 가짜이다. 시안 폴더와 그림 폴더의 이름은 시험마다 바꾼다. */
function repo(variants: string[] = ["A.tsx"], screens: string[] = ["45-sample-A.png"]) {
  const files = new Set(["desktop/scenarios/45-sample.ts", `${FOLDER}/scenario.ts`]);
  const dirs = new Map([[`${FOLDER}/variants`, variants], ["docs/plan/screens", screens]]);
  return { isFile: (path: string) => files.has(path), list: (dir: string) => dirs.get(dir) ?? [] };
}
const check = (text: string, at = repo()) => checkPlanText(text, 45, at);
const plan = (section: string) => `# 45. 예시\n\n## 1. 요청\n\n본문\n\n${section}\n## 9. 위험\n\n\`desktop/scenarios/45-sample.ts\`\n`;

const VARIANTS = "### 시안\n\n| id | 사용자가 보는 것 | core 가 지원할 것 |\n| --- | --- | --- |\n| `A` · 카드 | 대화 안의 카드 | 상태 |\n| **B** | 옆 패널 | 목록 |\n";
const LINK = "https://github.com/owner/repo/pull/12#issuecomment-345";
const CORE = "### core 범위\n\n| 화면 요소 | core 값 | 조각 |\n| :-- | --- | --: |\n| 카드 | 상태 | P1 |\n";
/** 승인 조건을 갖춘 절이다. 고칠 줄만 바꾼다. */
function approved(parts: { scenario?: string; variants?: string; picked?: string; reason?: string; core?: string } = {}) {
  const {
    scenario = `시나리오: \`${FOLDER}/scenario.ts\``,
    variants = VARIANTS,
    picked = "고른 시안: `A`",
    reason = `고른 근거: [사람의 선택](${LINK})`,
    core = CORE,
  } = parts;
  return plan(`## 8. 사용자 화면\n\n${scenario}\n\n${variants}\n${picked}\n${reason}\n\n${core}`);
}

describe("checkPlanText", () => {
  it("fails without the section", () => {
    expect(check("# 45. 예시\n\n## 1. 요청\n")).toEqual(["`## 사용자 화면` 절이 없다"]);
  });

  it("fails when the section has only its heading", () => {
    // 뒤 절의 시나리오 경로는 세지 않는다.
    expect(check(plan("## 8. 사용자 화면\n"))).toEqual(["절에 `화면 없음: <이유>` 도, 있는 시나리오 경로도 없다"]);
  });

  it("fails on a scenario path that does not exist", () => {
    expect(check(plan("## 사용자 화면\n\n`desktop/scenarios/45-missing.ts`\n"))).toEqual([
      "없는 시나리오: desktop/scenarios/45-missing.ts",
      "절에 `화면 없음: <이유>` 도, 있는 시나리오 경로도 없다",
    ]);
  });

  it("fails on an empty reason, also inside markdown", () => {
    expect(check(plan("## 8. 사용자 화면\n\n화면 없음:\n"))).toHaveLength(1);
    expect(check(plan("## 8. 사용자 화면\n\n`화면 없음:`\n"))).toHaveLength(1);
    expect(check(plan("## 8. 사용자 화면\n\n**화면 없음:** ``\n"))).toHaveLength(1);
  });

  it("reads the whole path, not a matching prefix", () => {
    expect(check(plan("## 사용자 화면\n\n`desktop/scenarios/45-sample.tsx`\n"))).toEqual([
      "시나리오 경로가 아니다 (desktop/scenarios/<이름>.ts 또는 <이름>/scenario.ts): desktop/scenarios/45-sample.tsx",
      "절에 `화면 없음: <이유>` 도, 있는 시나리오 경로도 없다",
    ]);
    expect(check(plan("## 사용자 화면\n\n`xdesktop/scenarios/45-sample.ts`\n"))).toHaveLength(1);
    expect(check(approved({ scenario: "시나리오는 desktop/scenarios/45-sample.ts." }))).toEqual([]);
  });

  it("passes with a reason, or with a scenario and the approval", () => {
    expect(check(plan("## 8. 사용자 화면\n\n화면 없음: CI 만 바꾼다.\n"))).toEqual([]);
    expect(check(approved())).toEqual([]);
  });

  it("asks a plan with a scenario for the approval", () => {
    expect(check(plan("## 사용자 화면\n\n시나리오: `desktop/scenarios/45-sample.ts`\n"))).toEqual([
      "`### 시안` 표에 시안이 2 개 이상이어야 한다. 하나만 낸다면 `시안 하나: <이유>` 를 적는다",
      "`고른 시안: <id>` 줄이 없다",
      "`고른 근거:` 에 사람이 시안을 고른 PR 댓글의 링크가 없다",
      "`### core 범위` 표에 행이 없다",
    ]);
  });
});

describe("plan approval (Q-44-6)", () => {
  it("fails while the variant is not picked", () => {
    expect(check(approved({ picked: "고른 시안: 대기 (사람과 같이 본다)" }))).toEqual(["고른 시안이 `대기` 이다. 사람과 시안을 보고 고른다 (plan 44 §5.8)"]);
  });

  it("fails on a picked id that the variant table does not have", () => {
    expect(check(approved({ picked: "고른 시안: C" }))).toEqual(["고른 시안 C 가 `### 시안` 표의 id 가 아니다 (A, B)"]);
  });

  it("fails without a link to the PR comment of the person", () => {
    const problem = "`고른 근거:` 에 사람이 시안을 고른 PR 댓글의 링크가 없다";
    expect(check(approved({ reason: "" }))).toEqual([problem]);
    expect(check(approved({ reason: "고른 근거: 회의에서 정함" }))).toEqual([problem]);
    expect(check(approved({ reason: "고른 근거: https://github.com/owner/repo/pull/12" }))).toEqual([problem]);
    expect(check(approved({ reason: "고른 근거: https://github.com/owner/repo/pull/12#discussion_r9" }))).toEqual([]);
    expect(check(approved({ reason: "고른 근거: https://github.com/owner/repo/pull/12#pullrequestreview-9" }))).toEqual([]);
  });

  it("fails on one variant without a reason", () => {
    const one = "### 시안\n\n| id | 보는 것 |\n| --- | --- |\n| A | 단추 |\n";
    expect(check(approved({ variants: one }))).toEqual(["`### 시안` 표에 시안이 2 개 이상이어야 한다. 하나만 낸다면 `시안 하나: <이유>` 를 적는다"]);
    expect(check(approved({ variants: `${one}\n시안 하나: \`\`\n` }))).toHaveLength(1);
    expect(check(approved({ variants: `${one}\n시안 하나: 단추 하나만 더한다.\n` }))).toEqual([]);
  });

  it("fails without rows in the core scope table", () => {
    expect(check(approved({ core: "" }))).toEqual(["`### core 범위` 표에 행이 없다"]);
    expect(check(approved({ core: "### core 범위\n\n| 화면 요소 | core 값 |\n| --- | --- |\n" }))).toEqual(["`### core 범위` 표에 행이 없다"]);
  });

  it("fails when a file of a variant that was not picked stays", () => {
    expect(check(approved(), repo(["A.tsx", "B.tsx"]))).toEqual([`고르지 않은 시안의 파일이 남았다: ${FOLDER}/variants/B.tsx`]);
    expect(check(approved(), repo([]))).toEqual([]);
  });
});

describe("picture of the picked variant (Q-44-5)", () => {
  it("passes with only the picture of the picked variant", () => {
    expect(check(approved(), repo(["A.tsx"], ["45-sample-A.png", "46-other-B.png"]))).toEqual([]);
  });

  it("fails without a picture", () => {
    expect(check(approved(), repo(["A.tsx"], []))).toEqual(["고른 시안의 그림이 없다: docs/plan/screens/45-<이름>-A.png"]);
  });

  it("fails with only the picture of another variant", () => {
    expect(check(approved(), repo(["A.tsx"], ["45-sample-B.png"]))).toEqual([
      "고른 시안의 그림이 없다: docs/plan/screens/45-<이름>-A.png",
      "고르지 않은 시안의 그림이 남았다: 45-sample-B.png",
    ]);
  });

  it("fails with the pictures of both variants", () => {
    expect(check(approved(), repo(["A.tsx"], ["45-sample-A.png", "45-sample-B.png"]))).toEqual(["고르지 않은 시안의 그림이 남았다: 45-sample-B.png"]);
  });
});

describe("checkScreens", () => {
  it("allows one small picture for each plan", () => {
    expect(checkScreens([{ name: "45-home.png", bytes: 1000 }, { name: "46-panel.png", bytes: MAX_SCREEN_BYTES }])).toEqual([]);
  });

  it("refuses a large picture, a second picture, and a bad name", () => {
    expect(checkScreens([
      { name: "45-home.png", bytes: MAX_SCREEN_BYTES + 1 },
      { name: "45-other.png", bytes: 10 },
      { name: "home.png", bytes: 10 },
    ])).toEqual([
      `45-home.png: ${MAX_SCREEN_BYTES + 1} 바이트이다. ${MAX_SCREEN_BYTES} 바이트 이하로 줄인다`,
      "home.png: 이름은 <기획 번호>-<이름>.png 이다",
      "plan 45: 그림은 한 장이다 (45-home.png, 45-other.png)",
    ]);
  });

  it("reads the plan number from the file name", () => {
    expect(planNumber("45-plan.md")).toBe(45);
    expect(planNumber("fast-gate.md")).toBeNull();
  });
});

describe("isCheckedPlan", () => {
  it("checks new plans and the older plans that are named", () => {
    expect(isCheckedPlan(44)).toBe(false);
    expect(isCheckedPlan(45)).toBe(true);
    expect(isCheckedPlan(null)).toBe(false);
    expect(isCheckedPlan(43, new Set([43]))).toBe(true);
  });
});
