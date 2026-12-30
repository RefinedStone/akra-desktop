// cd desktop && npm run scenario -- 65-context-settings
// 설정을 열고 같은 순간을 A와 B로 비교한다. 띠에서 단계를 바꾸면 그 단계의 예시로 돌아간다.
import type { Scenario, ScenarioStage } from "../../src/renderer/scenario/scenarioBridge";
import { answer } from "./core";
import { ListSettings } from "./variants/A";
import { BoardSettings } from "./variants/B";

function steps(text: string, ...clicks: string[]) {
  return { steps: ["settings-open", ...clicks].map(click => ({ click })), expect: { text: [text] } };
}

function step(name: string, text: string, ...clicks: string[]): ScenarioStage {
  return { name, ...steps(text, ...clicks) };
}

export const scenario: Scenario = {
  label: "65 맥락",
  ui: { homeCwd: "/work/moon-stream" },
  answer,
  bridge: {
    gitStatus: { ok: true, branch: "dev", files: [], truncated: false },
    gitBranchSummary: { ok: true, branch: "dev", remoteBranch: null, repository: null, base: null, commits: [], truncated: false, pullRequest: null, pullRequestError: null },
    gitFetchedAt: null, codexAppKnows: false,
  },
  stages: [
    step("처음", "잠글 프로젝트 고르기"),
    step("고르기", "잠글 프로젝트 2개", "cs-begin", "cs-lock-0", "cs-lock-2"),
    step("읽는중", "대화 900개 중"),
    step("멈춤", "대화 900개 중 360개 읽음"),
    step("실패", "대화 3개를 열지 못했어요"),
    step("완료", "대화 900개 중 900개 읽음"),
    step("잠그기", "잠김 3", "cs-lock-1"),
    step("풀기", "잠김 1", "cs-lock-0"),
    step("잊기", "되돌릴 수 없어요", "cs-forget-1"),
    step("잊은뒤", "이 대화는 다시 읽지 않아요", "cs-forget-1", "cs-confirm"),
    step("지우기", "검색용 사본만 지워요", "cs-clear"),
    step("지운뒤", "검색용 사본을 지웠어요", "cs-clear", "cs-confirm"),
    step("끄기", "맥락을 끌까요", "cs-off"),
    step("꺼짐", "맥락을 껐어요", "cs-off", "cs-confirm"),
  ],
  variants: [
    { id: "A", label: "A 목록", slots: { settings: ListSettings } },
    { id: "B", label: "B 두 칸", slots: { settings: BoardSettings }, stages: {
      "잠그기": steps("잠긴 프로젝트 3개", "cs-manage", "cs-lock-1"),
      "풀기": steps("잠긴 프로젝트 1개", "cs-manage", "cs-lock-0"),
      "잊기": steps("되돌릴 수 없어요", "cs-manage", "cs-forget-1"),
      "잊은뒤": steps("이 대화는 다시 읽지 않아요", "cs-manage", "cs-forget-1", "cs-confirm"),
    } },
  ],
};
