// 빈 시나리오이다: 바탕 답만으로 실제 앱이 뜨는지 본다 (plan 44 S1).
import type { Scenario } from "../src/renderer/scenario/scenarioBridge";

export const scenario: Scenario = {
  label: "빈 시나리오",
  stages: [{ name: "start", expect: { testIds: ["home"] } }],
};
