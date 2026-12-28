// plan 63 의 시안들이다: 설치된 스킬 패널에서 스킬을 찾고, 읽고, 대화에 넣고, 최신으로 바꾼다.
// 열기: `npm run scenario -- 63-skills` · 찍기: `npm run scenario:capture -- 63-skills`
import type { Scenario, ScenarioStage } from "../../src/renderer/scenario/scenarioBridge";
import { answer, listed, REPLY, WORKSPACE } from "./core";
import { SkillsA } from "./variants/A";

const open = ["thread-entry", "tools-more", "skills-toggle"];
const stage = (name: string, text: readonly string[], then: readonly string[] = []): ScenarioStage =>
  ({ name, steps: [...open, ...then].map((click) => ({ click })), expect: { testIds: ["skills-look"], text: [REPLY, ...text] } });

export const scenario: Scenario = {
  label: "plan 63 · 스킬",
  ui: { homeCwd: WORKSPACE },
  // 아무 출처도 연결하지 않은 PC, 스킬 하나를 읽을 때, 저장소 하나를 연결해 둔 PC, 업데이트에서 바뀐 것을 볼 때이다.
  stages: [stage("list", ["review-checklist"]), stage("read", ["권한 검사가 빠진 요청"], ["skill-open-review-checklist"]), stage("update", ["업데이트 있음"]), stage("changes", ["이 내용으로 바꾸기"], ["skill-open-review-checklist", "skill-show-changes"])],
  answer,
  bridge: { "skills.list": listed },
  variants: [
    { id: "A", label: "A · 찾아서 쓰기 먼저", slots: { "skills-panel": SkillsA } },
  ],
};
