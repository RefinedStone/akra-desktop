// 화면 시나리오(plan 44)의 시작점이다. `window.akra` 를 시나리오의 가짜로 놓고 실제 앱을 띄운다.
// 주소: `scenario.html?scenario=<이름>&stage=<단계>&variant=<시안>`. 이름은 `desktop/scenarios/<이름>.ts` 이거나, 시안이 있으면
// 폴더 `desktop/scenarios/<이름>/scenario.ts` 이다.
import { StrictMode, type ReactNode } from "react";
import { createRoot } from "react-dom/client";

import { SlotTableContext, type SlotTable } from "../slots";
import { BASE_SCENARIO } from "./baseScenario";
import { ScenarioBand } from "./ScenarioBand";
import { createScenarioBridge, type Scenario, type ScenarioRuntime, type ScenarioVariant } from "./scenarioBridge";

declare global {
  interface ImportMeta {
    /** Vite 가 빌드할 때 바꾸는 함수이다. renderer 의 tsconfig 는 Vite 의 타입을 읽지 않으므로 여기에 적는다. */
    glob<M>(pattern: string | string[]): Record<string, () => Promise<M>>;
  }
  interface Window {
    /** 캡처 도구가 읽는다: 단계, 호출 기록, 답이 없던 것, 구독 수. */
    __akraScenario?: ScenarioRuntime;
  }
}

const modules = import.meta.glob<{ scenario: Scenario }>(["../../../scenarios/*.ts", "../../../scenarios/*/scenario.ts"]);
const SCENARIOS = "../../../scenarios/";

async function start(): Promise<void> {
  const container = document.getElementById("root");
  if (!container) throw new Error("root element is missing");
  const query = new URLSearchParams(window.location.search);
  const name = query.get("scenario") ?? "empty";
  const path = [`${SCENARIOS}${name}.ts`, `${SCENARIOS}${name}/scenario.ts`].find((each) => Object.hasOwn(modules, each));
  const load = path ? modules[path] : undefined;
  if (!load) {
    const names = Object.keys(modules).map((each) => each.slice(SCENARIOS.length).replace(/(\/scenario)?\.ts$/, ""));
    container.textContent = `시나리오가 없다: ${name}. 있는 것: ${names.join(", ")}`;
    return;
  }
  const { scenario } = await load();
  const runtime = createScenarioBridge(scenario, BASE_SCENARIO, query.get("stage"), query.get("variant"));
  window.akra = runtime.bridge;
  window.__akraScenario = runtime;
  // 앱 모듈은 `window.akra` 를 놓은 뒤에 읽는다.
  const [{ App }, { useUiStore }] = await Promise.all([
    import("../App"), import("../session/uiStore"), import("../design/tokens.css"), import("../design/app.css"), import("../styles.css"),
  ]);
  if (scenario.ui) useUiStore.setState(scenario.ui);
  createRoot(container).render(
    <StrictMode>
      <ScenarioBand label={scenario.label} stages={scenario.stages.map((stage) => stage.name)} current={runtime.stage.name}
        variants={runtime.variants} variant={runtime.variant?.id ?? null} />
      <SlotTableContext.Provider value={slotTable(runtime.variant, runtime.stage.name, query.get("play") === "1")}>
        <App />
      </SlotTableContext.Provider>
    </StrictMode>,
  );
  try {
    for (const step of runtime.stage.steps ?? []) {
      if ("click" in step) (await visible(step.click)).click();
      else (await visible(step.scroll)).scrollIntoView({ block: "center" });
      // 누른 결과가 그려진 뒤에 다음 요소를 찾는다. 바로 찾으면 곧 사라질 요소를 누른다.
      await new Promise((resolve) => requestAnimationFrame(() => setTimeout(resolve, 0)));
    }
    runtime.steps.status = "done";
  } catch (error) {
    runtime.steps.status = "failed";
    runtime.steps.detail = String(error);
  }
}

const STEP_WAIT_MS = 10_000;

/** 시안의 단추가 단계를 바꾼다. 띠와 같이 페이지를 다시 연다. `play` 는 시안의 흐름이 이어지는지이다. */
function goToStage(stage: string, play = false): void {
  const query = new URLSearchParams(window.location.search);
  query.set("stage", stage);
  if (play) query.set("play", "1");
  else query.delete("play");
  window.location.search = query.toString();
}

/** 시안의 자리 표이다. 시안 컴포넌트에 지금 단계의 이름을 넘긴다. 한 번만 만들므로 컴포넌트가 다시 만들어지지 않는다. */
function slotTable(variant: ScenarioVariant | null, stage: string, playing: boolean): SlotTable {
  if (!variant) return {};
  return Object.fromEntries(
    Object.entries(variant.slots).map(([slot, Variant]) => [
      slot,
      ({ children }: { children?: ReactNode }) => <Variant stage={stage} goTo={goToStage} playing={playing}>{children}</Variant>,
    ]),
  );
}

/** `data-testid` 가 화면에 보일 때까지 기다린다. 끈 단추는 눌러도 아무 일이 없으므로, 켜질 때까지 기다린다. */
function visible(testId: string): Promise<HTMLElement> {
  const started = performance.now();
  return new Promise((resolve, reject) => {
    const look = () => {
      const found = [...document.querySelectorAll<HTMLElement>(`[data-testid="${CSS.escape(testId)}"]`)].find((element) => element.checkVisibility() && !element.matches(":disabled"));
      if (found) resolve(found);
      else if (performance.now() - started > STEP_WAIT_MS) reject(new Error(`step: ${testId} is not visible or stays disabled`));
      else setTimeout(look, 50);
    };
    look();
  });
}

void start();
