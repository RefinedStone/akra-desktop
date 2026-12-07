// #2914. One transient candidate from a live accepted turn. Never sends a conversation turn.
import type { TurnView } from "../conversation/transcript";

export interface PromptSource {
  threadId: string;
  turnId: string;
  user: string;
  assistant: string;
}
export interface PromptSnapshot {
  source: PromptSource;
  phase: "offered" | "pending" | "ready";
  candidate?: string;
}
export function completedPromptSource(threadId: string, turn: TurnView, acceptedUser: string): PromptSource | null {
  if (turn.status !== "completed" || !acceptedUser.trim() || acceptedUser.length > 4096 || /^\s*[\[{]/u.test(acceptedUser)) return null;
  const users = turn.items.filter(item => item.type === "userMessage");
  const user = users[0];
  if (users.length !== 1 || !user || user.content.length !== 1
      || user.content[0]?.type !== "text" || user.content[0].text !== acceptedUser) return null;
  const final = turn.items.filter(item => item.type === "agentMessage" && item.phase === "final_answer").at(-1);
  if (!final || final.type !== "agentMessage" || final.questions?.length || !final.text.trim() || final.text.length > 8192) return null;
  return { threadId, turnId: turn.id, user: acceptedUser, assistant: final.text };
}
function validCandidate(value: unknown): string | null {
  if (typeof value !== "string" || !value.trim() || [...value].length > 240
      || /[\p{Cc}\p{Cf}\u2028\u2029]/u.test(value.replaceAll("\u200d", ""))
      || /^\s*[\/[{]/u.test(value) || /(?:password|secret|api[_ -]?key|bearer\s|비밀번호|인증키|vault)/iu.test(value)) return null;
  return value.trim();
}
export class NextPromptController {
  private value: PromptSnapshot | null = null;
  private guard: (() => boolean) | null = null;
  private readonly listeners = new Set<() => void>();
  constructor(private readonly generate: (source: PromptSource) => Promise<unknown>) {}
  snapshot = (): PromptSnapshot | null => this.value;
  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
      if (!this.listeners.size) this.invalidate();
    };
  };
  private set(value: PromptSnapshot | null): void {
    this.value = value;
    for (const listener of this.listeners) listener();
  }
  invalidate(): void {
    this.guard = null;
    if (this.value !== null) this.set(null);
  }
  offer(source: PromptSource): void {
    this.invalidate();
    // No mounted composer means no offer on a later mount/replay.
    if (this.listeners.size) this.set({ phase: "offered", source });
  }
  start(offer: PromptSnapshot, guard: () => boolean): void {
    if (this.value !== offer || offer.phase !== "offered") return;
    if (!guard()) { this.invalidate(); return; }
    const pending: PromptSnapshot = { phase: "pending", source: offer.source };
    this.guard = guard;
    this.set(pending);
    void this.generate(offer.source).then(value => {
      if (this.value !== pending) return;
      const result = value as { status?: unknown; candidate?: unknown } | null;
      const candidate = result?.status === "completed" ? validCandidate(result.candidate) : null;
      if (!candidate || !guard()) { this.invalidate(); return; }
      this.set({ phase: "ready", source: offer.source, candidate });
    }, () => { if (this.value === pending) this.invalidate(); });
  }
  validate(): boolean {
    if (!this.guard?.()) { this.invalidate(); return false; }
    return true;
  }
  take(ready: PromptSnapshot): string | null {
    if (this.value !== ready || ready.phase !== "ready" || !this.validate()) return null;
    const text = ready.candidate ?? null;
    this.invalidate();
    return text;
  }
}
