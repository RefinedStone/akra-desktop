// 기획 문서의 화면 규칙을 본다 (plan 44 §5.5, Q-44-2). Node 의 기본 모듈만 쓴다: 의존성 설치 없이 돈다.
// - 번호 45 부터의 기획 문서는 `## 사용자 화면` 절을 가진다. 절에는 이유가 있는 `화면 없음: <이유>` 나
//   실제로 있는 `desktop/scenarios/<이름>.ts` 경로가 있다. 적은 시나리오 경로는 모두 있어야 한다.
// - `docs/plan/screens/` 의 그림은 `<기획 번호>-<이름>.png` 이고, 200 KB 이하이며, 기획 하나에 한 장이다.
import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

export const FIRST_PLAN = 45;
export const MAX_SCREEN_BYTES = 200 * 1024;
const SECTION = /^##\s+(?:\d+\.\s*)?사용자 화면\s*$/m;
const NO_SCREEN = /화면 없음:[ \t]*\S/;
const SCENARIO_PATH = /desktop\/scenarios\/[A-Za-z0-9._-]+\.ts/g;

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

/** 기획 문서 하나의 문제 목록이다. `scenarioExists` 는 저장소 기준 경로를 받는다. */
export function checkPlanText(text, scenarioExists) {
  const section = screenSection(text);
  if (section === null) return ["`## 사용자 화면` 절이 없다"];
  const paths = [...new Set(section.match(SCENARIO_PATH) ?? [])];
  const absent = paths.filter((path) => !scenarioExists(path));
  const problems = absent.map((path) => `없는 시나리오: ${path}`);
  if (!NO_SCREEN.test(section) && paths.length === absent.length) {
    problems.push("절에 `화면 없음: <이유>` 도, 있는 시나리오 경로도 없다");
  }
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
  const problems = [];
  for (const name of readdirSync(planDir).filter((file) => file.endsWith(".md")).sort()) {
    const plan = planNumber(name);
    if (plan === null || plan < FIRST_PLAN) continue;
    const text = readFileSync(join(planDir, name), "utf8");
    for (const problem of checkPlanText(text, (path) => existsSync(join(root, path)))) problems.push(`docs/plan/${name}: ${problem}`);
  }
  const screenDir = join(planDir, "screens");
  if (existsSync(screenDir)) {
    const entries = readdirSync(screenDir).map((name) => ({ name, bytes: statSync(join(screenDir, name)).size }));
    for (const problem of checkScreens(entries)) problems.push(`docs/plan/screens/${problem}`);
  }
  return problems;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const root = resolve(dirname(fileURLToPath(import.meta.url)), "..", "..");
  const problems = checkRepository(root);
  if (problems.length > 0) {
    console.error(`기획 화면 규칙 (plan 44 §5.5) 위반 ${problems.length} 건:\n- ${problems.join("\n- ")}`);
    process.exit(1);
  }
  console.log("기획 화면 규칙: 문제 없음");
}
