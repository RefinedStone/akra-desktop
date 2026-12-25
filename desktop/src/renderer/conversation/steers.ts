// 진행 중인 턴에 보낸 추가 지시이다. app-server 는 모델이 그 글을 읽을 때 기록하고 알린다. 긴 명령이 돌면 몇 분이 걸리므로,
// 그때까지 이 창이 보낸 글을 보인다.
import type { ThreadItem } from "../../shared/protocol/generated/v2/ThreadItem";
import type { Transcript, TurnView } from "./transcript";

type UserMessage = Extract<ThreadItem, { type: "userMessage" }>;

/** `item.id` 를 `clientUserMessageId` 로 보낸다. 기록된 글은 그것을 `clientId` 로 돌려준다. */
export interface Steer {
  threadId: string;
  turnId: string;
  item: UserMessage;
}

const written = (item: UserMessage) => item.content.flatMap((input) => (input.type === "text" ? [input.text] : [])).join("\n");

function recorded(steer: Steer, turn: TurnView): boolean {
  const messages = turn.items.filter((item) => item.type === "userMessage");
  // 옛 app-server 는 `clientId` 를 주지 않는다. 그때는 같은 턴의 같은 글로 본다. 첫 글은 턴을 시작한 글이므로 뺀다.
  return messages.some((item, index) => item.clientId === steer.item.id
    || (!item.clientId && index > 0 && turn.id === steer.turnId && written(item) === written(steer.item)));
}

/** 이 대화의 기록에 아직 없는 추가 지시이다. */
export function waitingSteers(steers: readonly Steer[], transcript: Transcript | null): Steer[] {
  return steers.filter((steer) => steer.threadId === transcript?.threadId && !transcript.turns.some((turn) => recorded(steer, turn)));
}
