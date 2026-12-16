// plan 43 dot 위임의 값(Proposed)을 위임 패널이 그릴 글자로 바꾼다. 컴포넌트는 이 값만 받는다 (plan 44 R3).
import type { DotRoomDelegation, DotUsageChange } from "../../shared/dotDelegation";

/** dot 이 나눈 하위 작업과 계정 사용량 변화 신호이다. 값이 있을 때만 그린다. */
export interface DotDelegationView {
  name: string;
  subagents: readonly { id: string; title: string; state: string; detail: string }[];
  resultMessage?: string;
  usage: string;
}

const SUBAGENT_STATES = { running: "진행 중", completed: "끝남", failed: "실패" } as const;
const clock = (at: number) => new Date(at).toISOString().slice(11, 19);
const windowName = (minutes: number) => minutes % 1440 === 0 ? `${minutes / 1440}일` : minutes % 60 === 0 ? `${minutes / 60}시간` : `${minutes}분`;

function usageText(change: DotUsageChange | null): string {
  if (!change) return "아직 재지 않음";
  if (change.kind === "unknown") return `알 수 없음 (${change.reason})`;
  const delta = change.after_percent - change.before_percent;
  return `${delta >= 0 ? "+" : ""}${delta}%p · ${change.limit_id} ${windowName(change.window_minutes)} 창 · ${change.before_percent}% → ${change.after_percent}%`;
}

export function dotView(dot: DotRoomDelegation): DotDelegationView {
  return {
    name: dot.dot_name,
    subagents: dot.subagents.map((agent) => ({
      id: agent.thread_id,
      title: agent.title,
      state: SUBAGENT_STATES[agent.state],
      detail: [
        agent.model ?? "모델 모름",
        agent.effort ? `effort ${agent.effort}` : "effort 모름",
        agent.started_at !== null && `${clock(agent.started_at)} 시작`,
        agent.ended_at !== null && `${clock(agent.ended_at)} 끝`,
      ].filter(Boolean).join(" · "),
    })),
    resultMessage: dot.result_message_id ?? undefined,
    usage: usageText(dot.usage_change),
  };
}
