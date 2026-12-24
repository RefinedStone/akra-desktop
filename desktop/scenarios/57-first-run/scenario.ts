// plan 57 의 시안이다: 처음 쓰는 사람이 무엇을 준비해야 하는지 알고 첫 부탁을 보낸다.
// 열기: `npm run scenario -- 57-first-run` · 찍기: `npm run scenario:capture -- 57-first-run`
import type { Scenario, ScenarioStage } from "../../src/renderer/scenario/scenarioBridge";
import { StartA } from "./variants/A";
import { StartB } from "./variants/B";
import { StartC } from "./variants/C";

const stage = (name: string, text: string): ScenarioStage => ({ name, expect: { testIds: ["home", "c57"], text: [text] } });

export const scenario: Scenario = {
  label: "plan 57 · 처음 실행",
  // 폴더만 고르면 될 때, 로그인하지 않았을 때, Codex 가 없을 때이다.
  stages: [stage("folder", "에이전트가 읽고 고칠 폴더입니다."), stage("login", "로그인해야 답을 받을 수 있습니다."), stage("codex", "Codex 를 실행하지 못했습니다.")],
  variants: [
    { id: "A", label: "A · 준비 목록", slots: { "home-start": StartA } },
    { id: "B", label: "B · 안내 창", slots: { "home-start": StartB } },
    { id: "C", label: "C · 막힌 것 한 줄", slots: { "home-start": StartC } },
  ],
};
