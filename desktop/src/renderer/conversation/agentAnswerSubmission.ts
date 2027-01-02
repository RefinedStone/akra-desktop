import { answerTarget, confirmAnswer } from "../../shared/agentAnswer";
import type { AgentUiBridge } from "../../shared/agentUi";
import { t } from "../../shared/i18n";
import { isDefiniteRejection } from "../rpc/jsonRpcClient";

type AnswerBridge = Pick<AgentUiBridge, "claimReply" | "finishReply">;

/** The main process owns the cross-window claim; only this user click sends the ordinary message. */
export async function submitAgentAnswer(
  bridge: AnswerBridge,
  threadId: string | null,
  text: string,
  isCurrent: () => boolean,
  send: (beforeSend: (id: number) => void) => Promise<string | undefined>,
): Promise<void> {
  const answer = answerTarget(text);
  if (!threadId || !answer || !isCurrent()) throw new Error(t("conversation.answerCheckConversation"));
  const token = await bridge.claimReply(threadId, { kind: answer.kind, id: answer.id });
  if (!token) throw new Error(t("conversation.answerElsewhere"));
  let dispatched = false;
  try {
    if (!isCurrent()) throw new Error(t("conversation.answerMoved"));
    await confirmAnswer(send(() => { dispatched = true; }));
    // Even an unexpected successful adapter without a dispatch hook must not unlock.
    dispatched = true;
  } catch (failure) {
    // A definite refusal had no effect: the same answer can go again.
    if (isDefiniteRejection(failure)) dispatched = false;
    throw dispatched ? new Error(t("conversation.answerNotConfirmed")) : failure;
  } finally {
    // On IPC failure the main claim remains closed; never retry an uncertain send.
    await bridge.finishReply(token, dispatched).catch(() => undefined);
  }
}
