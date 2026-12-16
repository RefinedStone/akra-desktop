// 화면 시나리오(plan 44)의 시작점이다. `window.akra` 를 시나리오의 가짜로 놓고 실제 앱을 띄운다.
// 주소: `scenario.html?scenario=<이름>&stage=<단계>`. 이름은 `desktop/scenarios/<이름>.ts` 이다.
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";

import { BASE_SCENARIO } from "./baseScenario";
import { ScenarioBand } from "./ScenarioBand";
import { createScenarioBridge, type Scenario, type ScenarioRuntime } from "./scenarioBridge";

declare global {
  interface ImportMeta {
    /** Vite 가 빌드할 때 바꾸는 함수이다. renderer 의 tsconfig 는 Vite 의 타입을 읽지 않으므로 여기에 적는다. */
    glob<M>(pattern: string): Record<string, () => Promise<M>>;
  }
  interface Window {
    /** 캡처 도구가 읽는다: 단계, 호출 기록, 답이 없던 것, 구독 수. */
    __akraScenario?: ScenarioRuntime;
  }
}

const modules = import.meta.glob<{ scenario: Scenario }>("../../../scenarios/*.ts");

async function start(): Promise<void> {
  const container = document.getElementById("root");
  if (!container) throw new Error("root element is missing");
  const query = new URLSearchParams(window.location.search);
  const name = query.get("scenario") ?? "empty";
  const path = `../../../scenarios/${name}.ts`;
  const load = Object.hasOwn(modules, path) ? modules[path] : undefined;
  if (!load) {
    container.textContent = `시나리오가 없다: ${name}. 있는 것: ${Object.keys(modules).map((path) => path.split("/").pop()).join(", ")}`;
    return;
  }
  const { scenario } = await load();
  const runtime = createScenarioBridge(scenario, BASE_SCENARIO, query.get("stage"));
  window.akra = runtime.bridge;
  window.__akraScenario = runtime;
  // 앱 모듈은 `window.akra` 를 놓은 뒤에 읽는다.
  const [{ App }] = await Promise.all([import("../App"), import("../design/tokens.css"), import("../design/app.css"), import("../styles.css")]);
  createRoot(container).render(
    <StrictMode>
      <ScenarioBand label={scenario.label} stages={scenario.stages.map((stage) => stage.name)} current={runtime.stage.name} />
      <App />
    </StrictMode>,
  );
}

void start();
