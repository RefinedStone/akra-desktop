import type { AttentionItem } from "../../shared/kernel-protocol/generated";
import type { Turn } from "../../shared/protocol/generated/v2/Turn";

export type AttentionFailure = { threadId: string; turnId: string; cwd: string; error: string; answer: string };
export type AttentionFailurePreview = AttentionFailure & { handOff(): boolean };

/** Terminal-turn attention revisions carry the recorded turn and event sequence. */
export function attentionFailureTurn(item: AttentionItem): string | null {
  if (item.subject.kind !== "thread" || item.cause !== "turn_failed") return null;
  return /^turn:([^:\r\n]+):[0-9]+$/.exec(item.revision)?.[1] ?? null;
}

function excerpt(text: string, limit: number): string {
  const trimmed = text.trim();
  return trimmed.length > limit ? trimmed.slice(0, limit - 1).replace(/[\ud800-\udbff]$/, "") + "…" : trimmed;
}

export function failedTurnDetails(threadId: string, cwd: string, turn: Pick<Turn, "id" | "status" | "items">, error: string | null): AttentionFailure | null {
  if (turn.status !== "failed") return null;
  const answer = turn.items.findLast(item => item.type === "agentMessage" && item.text.trim());
  return {
    threadId, cwd, turnId: turn.id,
    error: excerpt(error ?? "", 800),
    answer: excerpt(answer?.type === "agentMessage" ? answer.text : "", 2_000),
  };
}
