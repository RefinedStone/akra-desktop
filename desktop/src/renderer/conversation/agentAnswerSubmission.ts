import { confirmAnswer, parseAgentAnswer } from "../../shared/agentAnswer";
import type { AgentUiBridge } from "../../shared/agentUi";

type AnswerBridge = Pick<AgentUiBridge, "claimReply" | "finishReply">;

/** The main process owns the cross-window claim; only this user click sends the ordinary message. */
export async function submitAgentAnswer(
  bridge: AnswerBridge,
  threadId: string | null,
  text: string,
  isCurrent: () => boolean,
  send: (beforeSend: (id: number) => void) => Promise<string | undefined>,
): Promise<void> {
  const answer = parseAgentAnswer(text);
  if (!threadId || !answer || !isCurrent()) throw new Error("답을 보낼 대화를 다시 확인하세요.");
  const token = await bridge.claimReply(threadId, { kind: answer.kind, id: answer.id });
  if (!token) throw new Error("다른 창에서 이 답을 보내고 있거나 이미 보냈습니다. 대화 기록을 확인하세요.");
  let dispatched = false;
  try {
    if (!isCurrent()) throw new Error("답을 보낼 대화가 바뀌었습니다.");
    await confirmAnswer(send(() => { dispatched = true; }));
    // Even an unexpected successful adapter without a dispatch hook must not unlock.
    dispatched = true;
  } finally {
    // On IPC failure the main claim remains closed; never retry an uncertain send.
    await bridge.finishReply(token, dispatched).catch(() => undefined);
  }
}
