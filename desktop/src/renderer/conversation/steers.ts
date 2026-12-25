// 진행 중인 턴에 보낸 추가 지시이다. app-server 는 모델이 그 글을 읽을 때 기록하고 알린다. 긴 명령이 돌면 몇 분이 걸리므로,
// 그때까지 이 창이 보낸 글을 보인다.
import type { ThreadItem } from "../../shared/protocol/generated/v2/ThreadItem";
import type { Transcript } from "./transcript";

/** `item.id` 를 `clientUserMessageId` 로 보낸다. 기록된 글은 그것을 `clientId` 로 돌려준다. */
export interface Steer {
  threadId: string;
  turnId: string;
  item: Extract<ThreadItem, { type: "userMessage" }>;
}

/** 이 대화의 기록에 아직 없는 추가 지시이다. 글이 같은 것은 보지 않는다: 같은 글을 두 번 보낼 수 있다. */
export function waitingSteers(steers: readonly Steer[], transcript: Transcript | null): Steer[] {
  return steers.filter(({ threadId, item: { id } }) => threadId === transcript?.threadId
    && !transcript.turns.some((turn) => turn.items.some((item) => item.type === "userMessage" && item.clientId === id)));
}
