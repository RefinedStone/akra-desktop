// 기획 문서의 화면 규칙이다 (plan 44 §5.5, Q-44-2): 절 제목만으로는 통과하지 않는다.
import { describe, expect, it } from "vitest";

// @ts-expect-error -- plain ESM script without type declarations
import { checkPlanText, checkScreens, MAX_SCREEN_BYTES, planNumber } from "../scripts/check-plan-screens.mjs";

const existing = new Set(["desktop/scenarios/45-sample.ts"]);
const exists = (path: string) => existing.has(path);
const plan = (section: string) => `# 45. 예시\n\n## 1. 요청\n\n본문\n\n${section}\n## 9. 위험\n\n\`desktop/scenarios/45-sample.ts\`\n`;

describe("checkPlanText", () => {
  it("fails without the section", () => {
    expect(checkPlanText("# 45. 예시\n\n## 1. 요청\n", exists)).toEqual(["`## 사용자 화면` 절이 없다"]);
  });

  it("fails when the section has only its heading", () => {
    // 뒤 절의 시나리오 경로는 세지 않는다.
    expect(checkPlanText(plan("## 8. 사용자 화면\n"), exists)).toEqual(["절에 `화면 없음: <이유>` 도, 있는 시나리오 경로도 없다"]);
  });

  it("fails on a scenario path that does not exist", () => {
    expect(checkPlanText(plan("## 사용자 화면\n\n`desktop/scenarios/45-missing.ts`\n"), exists)).toEqual([
      "없는 시나리오: desktop/scenarios/45-missing.ts",
      "절에 `화면 없음: <이유>` 도, 있는 시나리오 경로도 없다",
    ]);
  });

  it("fails on an empty reason, also inside markdown", () => {
    expect(checkPlanText(plan("## 8. 사용자 화면\n\n화면 없음:\n"), exists)).toHaveLength(1);
    expect(checkPlanText(plan("## 8. 사용자 화면\n\n`화면 없음:`\n"), exists)).toHaveLength(1);
    expect(checkPlanText(plan("## 8. 사용자 화면\n\n**화면 없음:** ``\n"), exists)).toHaveLength(1);
  });

  it("reads the whole path, not a matching prefix", () => {
    expect(checkPlanText(plan("## 사용자 화면\n\n`desktop/scenarios/45-sample.tsx`\n"), exists)).toEqual([
      "시나리오 경로가 아니다 (desktop/scenarios/<이름>.ts): desktop/scenarios/45-sample.tsx",
      "절에 `화면 없음: <이유>` 도, 있는 시나리오 경로도 없다",
    ]);
    expect(checkPlanText(plan("## 사용자 화면\n\n`xdesktop/scenarios/45-sample.ts`\n"), exists)).toHaveLength(1);
    expect(checkPlanText(plan("## 사용자 화면\n\n시나리오는 desktop/scenarios/45-sample.ts.\n"), exists)).toEqual([]);
  });

  it("passes with a reason or an existing scenario", () => {
    expect(checkPlanText(plan("## 8. 사용자 화면\n\n화면 없음: CI 만 바꾼다.\n"), exists)).toEqual([]);
    expect(checkPlanText(plan("## 사용자 화면\n\n시나리오: `desktop/scenarios/45-sample.ts`\n"), exists)).toEqual([]);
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
