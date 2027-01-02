// 구독하지 않은 대화에 Codex 가 남겨 둔 일이다: Codex 앱에서 예약한 말과 켜진 목표. 대화를 구독하면(`thread/resume`) Codex 는
// 스스로 이것부터 시작한다. 오래된 부탁이 글자 하나에 실행되지 않도록, 구독하기 전에 읽고 사람에게 묻는다.
import type { QueuedSubmission } from "../../shared/protocol/generated/v2/QueuedSubmission";
import type { ThreadGoalGetResponse } from "../../shared/protocol/generated/v2/ThreadGoalGetResponse";
import { JsonRpcError } from "../rpc/jsonRpcClient";

export interface Leftover {
  queued: readonly { id: string; text: string }[];
  /** 켜진 목표의 글이다. 멈추거나 끝난 목표는 스스로 시작하지 않는다. */
  goal: string | null;
}

type Request = <T>(method: string, params: unknown) => Promise<T>;

/** JSON-RPC 의 내부 오류이다. 서버가 읽지 못한 것이므로 남은 일이 없다는 뜻이 아니다. */
const INTERNAL_ERROR = -32603;

/** 옛 Codex 는 이 요청을 모르고, 이 기능을 끈 Codex 는 거절한다. 그때는 남은 일도 없다. */
export function refused(error: unknown): null {
  if (error instanceof JsonRpcError && error.code !== INTERNAL_ERROR) return null;
  throw error;
}

export async function readLeftover(request: Request, threadId: string): Promise<Leftover | null> {
  const [queue, goal] = await Promise.all([
    request<{ data: QueuedSubmission[] }>("thread/queue/list", { threadId, limit: 100 }).catch(refused),
    request<ThreadGoalGetResponse>("thread/goal/get", { threadId }).catch(refused),
  ]);
  const queued = (queue?.data ?? []).map(({ id, input }) => ({ id, text: input.flatMap((part) => (part.type === "text" ? [part.text] : [])).join("\n") }));
  const objective = goal?.goal?.status === "active" ? goal.goal.objective : null;
  return queued.length > 0 || objective !== null ? { queued, goal: objective } : null;
}
