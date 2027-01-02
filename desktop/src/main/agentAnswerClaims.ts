// One claim per thread and answer id, shared by all windows in this main process.
// A dispatched or uncertain reply is never unlocked for a second transmission.
import { randomUUID } from "node:crypto";
import { isAgentAnswerId, type AgentAnswerTarget } from "../shared/agentAnswer";
import { t } from "../shared/i18n";

const MAX_CLAIMS = 4096;
type Claim = { readonly key: string; readonly owner: number };

export class AgentAnswerClaims {
  private readonly claimed = new Set<string>();
  private readonly pending = new Map<string, Claim>();

  claim(owner: number, threadId: string, target: unknown): string | null {
    const answer = target as Partial<AgentAnswerTarget> | null;
    if (!answer || (answer.kind !== "ask" && answer.kind !== "view" && answer.kind !== "question") || !isAgentAnswerId(answer.id)) {
      throw new Error(t("main.answerIdInvalid"));
    }
    const key = JSON.stringify([threadId, answer.kind, answer.id]);
    if (this.claimed.has(key)) return null;
    // Fail closed rather than evict a receipt that may still be awaiting history.
    if (this.claimed.size >= MAX_CLAIMS) throw new Error(t("main.answerLimit"));
    const token = randomUUID();
    this.claimed.add(key);
    this.pending.set(token, { owner, key });
    return token;
  }

  finish(owner: number, token: unknown, dispatched: unknown): void {
    if (typeof token !== "string" || typeof dispatched !== "boolean") return;
    const claim = this.pending.get(token);
    if (!claim || claim.owner !== owner) return;
    this.pending.delete(token);
    if (!dispatched) this.claimed.delete(claim.key);
  }
}
