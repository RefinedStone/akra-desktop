// plan 43 의 dot 위임이 위임 기록에 더할 값이다 (plan 44 R5: 답의 타입이 먼저이다).
// Proposed: 아직 kernel 이 보내지 않는다. 화면 시나리오 `desktop/scenarios/43-dot-delegation/core.ts` 만 보낸다.
// plan 43 P1 – P3 이 끝나면 생성 타입(`npm run generate:kernel-protocol`)으로 바꾼다.

/** dot 이 일을 나누어 맡긴 하위 작업 하나이다. 모델, effort, 시각을 읽을 수 있는지는 plan 43 M0-2 가 확인한다. */
export interface DotSubagent {
  readonly thread_id: string;
  readonly title: string;
  readonly model: string | null;
  readonly effort: string | null;
  readonly state: "running" | "completed" | "failed";
  readonly started_at: number | null;
  readonly ended_at: number | null;
}

/** 계정 사용량 변화 신호이다 (plan 43 §5.5). 계정, 버킷, 창이 같을 때만 숫자이다. 나머지는 `unknown` 이다. */
export type DotUsageChange =
  | {
      readonly kind: "measured";
      readonly limit_id: string;
      readonly window_minutes: number;
      readonly before_percent: number;
      readonly after_percent: number;
    }
  | { readonly kind: "unknown"; readonly reason: string };

/** `dot_room` 백엔드로 간 위임의 값이다. 위임 기록(`Delegation`)의 `dot_room` 칸에 온다. */
export interface DotRoomDelegation {
  readonly dot_name: string;
  readonly subagents: readonly DotSubagent[];
  /** plan 43 §5.2.1 의 규칙으로 받아들인 결과 메시지이다. null 이면 아직 결과가 없다. */
  readonly result_message_id: string | null;
  /** null 이면 아직 재지 않았다. */
  readonly usage_change: DotUsageChange | null;
}
