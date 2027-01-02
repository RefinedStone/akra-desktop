// 시안 바꾸기의 예시이다 (plan 44 S7). 기획은 이 폴더 모양을 따른다: `core.ts` (core 값과 답), `variants/` (시안), 이 파일
// (단계와 시안을 묶는다). 기존 앱은 그대로 그리고, 시안은 자리(`Slot`)에만 들어간다. 걸어 보기:
// `npm run scenario -- example-variants`.
import type { Scenario } from "../../src/renderer/scenario/scenarioBridge";
import { answer } from "./core";
import { TopBarNotice } from "./variants/A";
import { MainList } from "./variants/B";

const home = { text: ["무엇을 할까요?"] };

export const scenario: Scenario = {
  label: "예시 · 시안 바꾸기",
  stages: [
    { name: "quiet", expect: home },
    { name: "waiting", expect: home },
  ],
  answer,
  variants: [
    {
      id: "A",
      label: "A · 위 막대 알림",
      slots: { "top-bar": TopBarNotice },
      stages: { waiting: { steps: [], expect: { testIds: ["example-attention-banner"], text: ["확인할 것 2개"] } } },
    },
    {
      id: "B",
      label: "B · 본문 목록",
      slots: { main: MainList },
      stages: {
        quiet: { steps: [], expect: { testIds: ["example-attention-list"], text: ["확인할 것이 없습니다."] } },
        waiting: { steps: [], expect: { testIds: ["example-attention-list"], text: ["시험 실행이 실패했습니다"] } },
      },
    },
  ],
};
