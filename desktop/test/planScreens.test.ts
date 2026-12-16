// 기획 문서의 화면 규칙과 승인 조건이다 (plan 44 §5.7, Q-44-2, Q-44-5, Q-44-6): 절 제목만으로는 통과하지 않는다.
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { describe, expect, it } from "vitest";

// @ts-expect-error -- plain ESM script without type declarations
import { checkPlanText, checkRepository, checkScreens, isCheckedPlan, MAX_SCREEN_BYTES, planNumber } from "../scripts/check-plan-screens.mjs";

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

  it("does not count an empty or repeated id as a variant", () => {
    const table = (rows: string) => `### 시안\n\n| id | 보는 것 |\n| --- | --- |\n${rows}`;
    const tooFew = "`### 시안` 표에 시안이 2 개 이상이어야 한다. 하나만 낸다면 `시안 하나: <이유>` 를 적는다";
    expect(check(approved({ variants: table("| A | 카드 |\n| A | 패널 |\n") }))).toEqual(["`### 시안` 표에 같은 id 가 두 번 있다: A", tooFew]);
    expect(check(approved({ variants: table("| A | 카드 |\n| `` | 패널 |\n") }))).toEqual(["`### 시안` 표에 id(첫 칸)가 빈 행이 있다", tooFew]);
  });

  it("keeps an underscore inside an id, as the scenario does", () => {
    const variants = "### 시안\n\n| id | 보는 것 |\n| --- | --- |\n| `card_left` | 왼쪽 카드 |\n| **card_right** | 오른쪽 카드 |\n";
    const picked = "고른 시안: `card_left`";
    const at = (files: string[], screens: string[]) => check(approved({ variants, picked }), repo(files, screens));
    expect(at(["card_left.tsx"], ["45-sample-card_left.png"])).toEqual([]);
    expect(at(["card_left.tsx", "card_right.tsx"], ["45-sample-card_left.png", "45-sample-card_right.png"])).toEqual([
      `고르지 않은 시안의 파일이 남았다: ${FOLDER}/variants/card_right.tsx`,
      "고르지 않은 시안의 그림이 남았다: 45-sample-card_right.png",
    ]);
    expect(check(approved({ picked: "**고른 시안:** _A_" }))).toEqual([]);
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
  it("checks new plans, and an older plan whose screen section has a picked line", () => {
    expect(isCheckedPlan(45, "")).toBe(true);
    expect(isCheckedPlan(null, approved())).toBe(false);
    expect(isCheckedPlan(43, plan("## 사용자 화면\n\n시나리오: `desktop/scenarios/45-sample.ts`\n"))).toBe(false);
    expect(isCheckedPlan(43, approved({ picked: "고른 시안: 대기" }))).toBe(true);
    // 규칙을 설명하는 글 속의 `고른 시안:` 은 줄의 처음이 아니므로 세지 않는다.
    expect(isCheckedPlan(44, plan("## 사용자 화면\n\n화면 없음: 규칙만 적는다. 문서에 `고른 시안: <id>` 를 둔다.\n"))).toBe(false);
  });
});

/**
 * `Dev Gate` 는 base 의 검사기로 PR 의 파일(`--root`)을 본다. S9 에서 plan 43 에 `고른 시안:` 줄을 더한 PR 은 그 PR 에서 바로
 * 검사를 받아야 한다. 검사기는 이 저장소의 것이고, 파일은 따로 만든 폴더의 것이다.
 */
describe("checking the files of another tree (--root)", () => {
  const SCRIPT = join(__dirname, "..", "scripts", "check-plan-screens.mjs");
  function tree(picked: string): string {
    const root = mkdtempSync(join(tmpdir(), "plan-check-"));
    const write = (path: string, text: string) => {
      mkdirSync(dirname(join(root, path)), { recursive: true });
      writeFileSync(join(root, path), text);
    };
    const doc = approved({ scenario: "시나리오: `desktop/scenarios/43-dot/scenario.ts`", picked }).replace("# 45. 예시", "# 43. 예시");
    write("docs/plan/43-dot.md", doc);
    write("docs/plan/42-old.md", "# 42. 옛 기획\n\n본문\n");
    write("desktop/scenarios/43-dot/scenario.ts", "export {};\n");
    write("desktop/scenarios/43-dot/variants/A.tsx", "export {};\n");
    write("docs/plan/screens/43-dot-A.png", "png");
    return root;
  }

  it("fails while plan 43 waits, and passes once a person picked", () => {
    const waiting = tree("고른 시안: 대기");
    const picked = tree("고른 시안: A");
    try {
      expect(checkRepository(waiting)).toEqual(["docs/plan/43-dot.md: 고른 시안이 `대기` 이다. 사람과 시안을 보고 고른다 (plan 44 §5.8)"]);
      expect(() => execFileSync(process.execPath, [SCRIPT, "--root", waiting], { stdio: "pipe" })).toThrow(/대기/);
      expect(checkRepository(picked)).toEqual([]);
      expect(execFileSync(process.execPath, [SCRIPT, "--root", picked], { encoding: "utf8" })).toContain("문제 없음");
    } finally {
      rmSync(waiting, { recursive: true, force: true });
      rmSync(picked, { recursive: true, force: true });
    }
  });
});
