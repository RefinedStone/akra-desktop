// 예시 시나리오의 core 층이다 (plan 44 §5.2): 단계마다의 core 값과, 그 값으로 만든 kernel 의 답이다. 기존 앱은 답을 읽고
// 시안은 값을 읽는다. 타입은 계약 타입이다. 시안이 여기에 없는 값을 쓰면 `npm run check` 가 실패한다. 그 값이 필요하면
// 먼저 계약 타입과 이 값에 더한다.
import { KERNEL_METHOD, type AttentionItem, type KernelQuery } from "../../src/shared/kernel-protocol/generated";
import type { GatewayAnswer } from "../../src/renderer/scenario/scenarioBridge";

export interface ExampleCore {
  attention: readonly AttentionItem[];
}

const WAITING: readonly AttentionItem[] = [
  {
    id: "att_example_approval",
    cause: "approval_pending",
    subject: { id: "thr_example_build", kind: "thread" },
    summary: "명령 실행 승인을 기다립니다",
    next: [{ step: "ask_user" }],
    revision: "1",
  },
  {
    id: "att_example_failed",
    cause: "turn_failed",
    subject: { id: "thr_example_tests", kind: "thread" },
    summary: "시험 실행이 실패했습니다",
    next: [{ step: "resend" }],
    revision: "1",
  },
];

export function coreAt(stage: string): ExampleCore {
  return { attention: stage === "waiting" ? WAITING : [] };
}

/** 시나리오의 `answer` 이다. */
export function answer(method: string, params: unknown, stage: string): GatewayAnswer | undefined {
  const query = (params as { query?: KernelQuery } | null)?.query;
  if (method !== KERNEL_METHOD.query || query?.type !== "attention") return undefined;
  return { result: { type: "attention", items: coreAt(stage).attention } };
}
