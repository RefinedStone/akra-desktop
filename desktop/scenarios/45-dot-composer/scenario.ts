// plan 45 의 시안이다: 열린 Codex 대화의 입력창에서 dot 에 보내고, 보낼 때 모델과 effort 를 고른다.
// 시작 상태: dot 준비, Codex 와 나눈 대화 "PR 리뷰" 가 열려 있다. 대화 위의 dot 줄은 없앤다.
// 사람이 시안 B (dot 칸 따로) 를 골랐다 (PR #3846). A 의 코드는 고른 뒤에 지웠다.
// 열기: `npm run scenario -- 45-dot-composer` · 찍기: `npm run scenario:capture -- 45-dot-composer`
import type { Scenario, ScenarioStep, StageExpect } from "../../src/renderer/scenario/scenarioBridge";
import { answer, WORKSPACE } from "./core";
import { NoDotBar, NoProductCard } from "./shared";
import { ComposerB, LaneB } from "./variants/B";

const STAGES = ["compose", "pick", "sent", "queued", "result", "handoff"] as const;
type StageName = (typeof STAGES)[number];
const open: readonly ScenarioStep[] = [{ click: "thread-entry" }];
/** Codex 와 나눈 앞 대화이다. 그대로 보인다. */
const CODEX_REPLY = "변경 파일은 store.rs, claim.rs, live.rs 세 개입니다.";
const RESULT_HEAD = "변경 파일 3개를 나누어 보았습니다.";

function stage(name: StageName) {
  return { name, steps: open, expect: { testIds: ["composer-input"], text: [CODEX_REPLY] } };
}

/** 시안의 단계마다 기대 화면이다. 시안의 값은 단계의 기대를 덮으므로 공통 기대(입력창, 앞 대화)를 다시 넣는다. */
function each(own: Record<StageName, StageExpect>, steps: (name: StageName) => readonly ScenarioStep[]) {
  return Object.fromEntries(STAGES.map((name) => [name, {
    steps: steps(name),
    expect: { testIds: ["composer-input", ...(own[name].testIds ?? [])], text: [CODEX_REPLY, ...(own[name].text ?? [])] },
  }]));
}

export const scenario: Scenario = {
  label: "plan 45 · 입력창에서 dot 에 보내기",
  ui: { homeCwd: WORKSPACE },
  stages: [stage("compose"), stage("pick"), stage("sent"), stage("queued"), stage("result"), stage("handoff")],
  answer,
  variants: [
    {
      id: "B",
      label: "B · dot 칸 따로",
      slots: { "conversation-top": NoDotBar, composer: ComposerB, "conversation-end": NoProductCard, "right-panel": LaneB },
      stages: each({
        compose: { testIds: ["dot-send-menu", "codex-send"] },
        pick: { testIds: ["dot-send-pop", "dot-effort-chip", "dot-send-confirm"] },
        sent: { testIds: ["dot-strip-b", "dot-lane-b", "dot-lane-job"], text: ["dot 이 일하는 중"] },
        queued: { testIds: ["dot-lane-job", "dot-cancel"], text: ["줄에 섬"] },
        result: { testIds: ["dot-lane-result", "dot-handoff"], text: ["결과 도착", RESULT_HEAD] },
        handoff: { testIds: ["dot-lane-b", "codex-send"], text: ["결과 도착"] },
      }, () => open),
    },
  ],
};
