// 기획 문서의 화면 규칙과 승인 조건을 본다 (plan 44 §5.7, Q-44-2, Q-44-5, Q-44-6). Node 의 기본 모듈만 쓴다: 의존성 설치
// 없이 돈다. `Dev Gate` 가 base 의 이 스크립트로 PR 의 파일을 검사한다: `--root <폴더>`.
// - 번호 45 부터의 기획 문서는 `## 사용자 화면` 절을 가진다. 그보다 앞의 기획은 절에 `고른 시안:` 줄이 있으면 검사한다
//   (S9 의 plan 43). 그래서 그 줄을 더한 PR 에서 base 의 검사기가 바로 검사한다. 절에는 이유가 있는 `화면 없음: <이유>` 나
//   실제로 있는 시나리오 경로(`desktop/scenarios/<이름>.ts` 또는 `desktop/scenarios/<이름>/scenario.ts`)가 있다.
// - 시나리오가 있는 기획은 승인 조건을 갖춘다: `### 시안` 표 (2 행 이상, 또는 1 행과 `시안 하나: <이유>`), 표의 id 인
//   `고른 시안:`, PR 댓글 링크인 `고른 근거:`, 1 행 이상의 `### core 범위` 표, 고른 시안의 그림 한 장
//   (`<번호>-<이름>-<id>.png`). 시나리오 폴더의 `variants/` 에는 고른 시안의 파일만 있다.
// - `docs/plan/screens/` 의 그림은 `<기획 번호>-<이름>.png` 이고, 200 KB 이하이며, 기획 하나에 한 장이다.
import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

export const FIRST_PLAN = 45;
export const MAX_SCREEN_BYTES = 200 * 1024;
const SECTION = /^##\s+(?:\d+\.\s*)?사용자 화면\s*$/m;
const NO_SCREEN = /화면 없음:(.*)$/gm;
// 경로는 앞뒤 구분자(공백, 백틱, 괄호 등)까지 통째로 읽는다. `desktop/scenarios/a.tsx` 를 `a.ts` 로 읽지 않는다.
const SCENARIO_TOKEN = /(?<![\w./-])desktop\/scenarios\/[^\s`'"()<>\[\]]*/g;
const SCENARIO_FILE = /^desktop\/scenarios\/(?:[A-Za-z0-9._-]+\.ts|[A-Za-z0-9._-]+\/scenario\.ts)$/;
const SCREEN_DIR = "docs/plan/screens";
// 사람이 시안을 고른 PR 댓글이다: 대화 댓글, 코드 줄 댓글, 리뷰.
const PR_COMMENT = /https:\/\/github\.com\/[\w.-]+\/[\w.-]+\/pull\/\d+#(?:issuecomment-\d+|discussion_r\d+|pullrequestreview-\d+)/;
// 마크다운 표기(백틱, 강조, 괄호)와 공백만 있으면 이유가 아니다.
const MARKUP = /[\s`*_~<>()[\]]/g;

/**
 * 감싸는 마크다운 표기를 뺀 첫 낱말이다. id 안의 `_` 는 남긴다 (시나리오의 id 와 같다).
 * 예: "**`A`** · 카드" 는 "A", "card_left" 는 "card_left", "_A_" 는 "A" 이다.
 */
function firstWord(text) {
  const word = text.replace(/[`*<>()[\]]/g, " ").trim().split(/\s+/)[0];
  return word.replace(/^[_~]+|[_~]+$/g, "");
}

/** 파일 이름의 기획 번호이다. 번호로 시작하지 않으면 null 이다. */
export function planNumber(fileName) {
  const match = /^(\d+)-/.exec(fileName);
  return match ? Number(match[1]) : null;
}

/** `## 사용자 화면` 절의 본문이다. 절이 없으면 null 이다. */
export function screenSection(text) {
  const match = SECTION.exec(text);
  if (!match) return null;
  const rest = text.slice(match.index + match[0].length);
  const next = /^##\s/m.exec(rest);
  return next ? rest.slice(0, next.index) : rest;
}

/** 검사하는 기획인가: 번호 45 부터, 또는 `## 사용자 화면` 절에 `고른 시안:` 줄이 있는 앞의 기획 (Q-44-4). */
export function isCheckedPlan(plan, text) {
  if (plan === null) return false;
  if (plan >= FIRST_PLAN) return true;
  const section = screenSection(text);
  return section !== null && lineValue(section, "고른 시안:") !== null;
}

/** 이유가 있는 `<표지> <이유>` 줄이 있는가. 예: `화면 없음: CI 만 바꾼다`. */
function hasReason(section, label) {
  return [...section.matchAll(label)].some((match) => match[1].replace(MARKUP, "").length > 0);
}

/** 표지로 시작하는 줄(앞의 목록 표시와 강조는 된다)에서 표지 뒤의 글이다. 줄이 없으면 null 이다. */
function lineValue(section, label) {
  const match = new RegExp(`^[\\s>*_\`-]*${label}(.*)$`, "m").exec(section);
  return match ? match[1] : null;
}

/** `### <제목>` 아래 표의 행마다 첫 칸이다. 머리 행과 구분 행은 뺀다. 표가 없으면 []이다. */
export function tableFirstCells(section, title) {
  const match = new RegExp(`^###\\s+${title}\\s*$`, "m").exec(section);
  if (!match) return [];
  const rest = section.slice(match.index + match[0].length);
  const next = /^#{2,3}\s/m.exec(rest);
  const rows = (next ? rest.slice(0, next.index) : rest).split("\n").filter((line) => line.trim().startsWith("|"));
  return rows
    .slice(1)
    .filter((row) => !/^\s*\|[\s:|-]+$/.test(row))
    .map((row) => firstWord(row.trim().slice(1).split("|")[0]));
}

/**
 * 기획 문서 하나의 문제 목록이다. `plan` 은 기획 번호이다. `repo` 는 저장소 기준 경로로 읽는다: `isFile(path)` 은 일반
 * 파일인지, `list(dir)` 은 폴더의 이름들이다 (없으면 []).
 */
export function checkPlanText(text, plan, repo) {
  const section = screenSection(text);
  if (section === null) return ["`## 사용자 화면` 절이 없다"];
  const paths = [...new Set(section.match(SCENARIO_TOKEN) ?? [])].map((path) => path.replace(/[.,:;]+$/, ""));
  const problems = [];
  const found = [];
  for (const path of paths) {
    if (!SCENARIO_FILE.test(path)) problems.push(`시나리오 경로가 아니다 (desktop/scenarios/<이름>.ts 또는 <이름>/scenario.ts): ${path}`);
    else if (!repo.isFile(path)) problems.push(`없는 시나리오: ${path}`);
    else found.push(path);
  }
  if (found.length > 0) return [...problems, ...checkApproval(section, plan, found, repo)];
  if (!hasReason(section, NO_SCREEN)) problems.push("절에 `화면 없음: <이유>` 도, 있는 시나리오 경로도 없다");
  return problems;
}

/** 시나리오가 있는 기획의 승인 조건이다 (Q-44-6): 시안 표, 고른 시안과 근거, core 범위 표, 고른 시안의 파일과 그림. */
function checkApproval(section, plan, scenarios, repo) {
  const problems = [];
  // 빈 id 와 겹친 id 는 시안으로 세지 않는다. 그런 표로는 비교할 시안이 둘이라고 할 수 없다.
  const cells = tableFirstCells(section, "시안");
  const variants = [...new Set(cells.filter(Boolean))];
  if (cells.some((id) => !id)) problems.push("`### 시안` 표에 id(첫 칸)가 빈 행이 있다");
  const repeated = [...new Set(cells.filter((id, index) => id && cells.indexOf(id) !== index))];
  if (repeated.length) problems.push(`\`### 시안\` 표에 같은 id 가 두 번 있다: ${repeated.join(", ")}`);
  const single = hasReason(section, /시안 하나:(.*)$/gm);
  if (variants.length < 2 && !(variants.length === 1 && single)) {
    problems.push("`### 시안` 표에 시안이 2 개 이상이어야 한다. 하나만 낸다면 `시안 하나: <이유>` 를 적는다");
  }
  const pickedLine = lineValue(section, "고른 시안:");
  const picked = pickedLine === null ? null : firstWord(pickedLine);
  if (!picked) problems.push("`고른 시안: <id>` 줄이 없다");
  else if (picked === "대기") problems.push("고른 시안이 `대기` 이다. 사람과 시안을 보고 고른다 (plan 44 §5.8)");
  else if (!variants.includes(picked)) problems.push(`고른 시안 ${picked} 가 \`### 시안\` 표의 id 가 아니다 (${variants.join(", ") || "표 없음"})`);
  if (!PR_COMMENT.test(lineValue(section, "고른 근거:") ?? "")) problems.push("`고른 근거:` 에 사람이 시안을 고른 PR 댓글의 링크가 없다");
  if (tableFirstCells(section, "core 범위").length === 0) problems.push("`### core 범위` 표에 행이 없다");
  if (!picked || !variants.includes(picked)) return problems;
  for (const scenario of scenarios.filter((path) => path.endsWith("/scenario.ts"))) {
    const dir = `${scenario.slice(0, -"scenario.ts".length)}variants`;
    const others = repo.list(dir).filter((name) => !name.startsWith(`${picked}.`));
    if (others.length) problems.push(`고르지 않은 시안의 파일이 남았다: ${others.map((name) => `${dir}/${name}`).join(", ")}`);
  }
  const screens = repo.list(SCREEN_DIR).filter((name) => planNumber(name) === plan);
  if (!screens.some((name) => name.endsWith(`-${picked}.png`))) problems.push(`고른 시안의 그림이 없다: ${SCREEN_DIR}/${plan}-<이름>-${picked}.png`);
  const unpicked = screens.filter((name) => !name.endsWith(`-${picked}.png`));
  if (unpicked.length) problems.push(`고르지 않은 시안의 그림이 남았다: ${unpicked.join(", ")}`);
  return problems;
}

/** `docs/plan/screens/` 의 그림 목록(이름과 크기)의 문제 목록이다. */
export function checkScreens(entries) {
  const problems = [];
  const plans = new Map();
  for (const { name, bytes } of entries) {
    const plan = planNumber(name);
    if (plan === null || !name.endsWith(".png")) {
      problems.push(`${name}: 이름은 <기획 번호>-<이름>.png 이다`);
      continue;
    }
    if (bytes > MAX_SCREEN_BYTES) problems.push(`${name}: ${bytes} 바이트이다. ${MAX_SCREEN_BYTES} 바이트 이하로 줄인다`);
    plans.set(plan, [...(plans.get(plan) ?? []), name]);
  }
  for (const [plan, names] of plans) {
    if (names.length > 1) problems.push(`plan ${plan}: 그림은 한 장이다 (${names.join(", ")})`);
  }
  return problems;
}

/** 저장소 전체의 문제 목록이다. 문제마다 파일 이름을 앞에 붙인다. */
export function checkRepository(root) {
  const planDir = join(root, "docs", "plan");
  const repo = {
    isFile: (path) => existsSync(join(root, path)) && statSync(join(root, path)).isFile(),
    list: (dir) => (existsSync(join(root, dir)) ? readdirSync(join(root, dir)).sort() : []),
  };
  const problems = [];
  for (const name of readdirSync(planDir).filter((file) => file.endsWith(".md")).sort()) {
    const plan = planNumber(name);
    if (plan === null) continue;
    const text = readFileSync(join(planDir, name), "utf8");
    if (!isCheckedPlan(plan, text)) continue;
    for (const problem of checkPlanText(text, plan, repo)) problems.push(`docs/plan/${name}: ${problem}`);
  }
  const screenDir = join(planDir, "screens");
  if (existsSync(screenDir)) {
    const entries = readdirSync(screenDir).map((name) => ({ name, bytes: statSync(join(screenDir, name)).size }));
    for (const problem of checkScreens(entries)) problems.push(`docs/plan/screens/${problem}`);
  }
  return problems;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  // `--root <폴더>` 는 검사할 저장소이다. 없으면 이 스크립트가 든 저장소이다.
  const at = process.argv.indexOf("--root");
  const root = at > 0 ? resolve(process.argv[at + 1]) : resolve(dirname(fileURLToPath(import.meta.url)), "..", "..");
  const problems = checkRepository(root);
  if (problems.length > 0) {
    console.error(`기획 화면 규칙 (plan 44 §5.7) 위반 ${problems.length} 건:\n- ${problems.join("\n- ")}`);
    process.exit(1);
  }
  console.log("기획 화면 규칙: 문제 없음");
}
