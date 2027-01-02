// #2914. One transient candidate from a live accepted turn. Never sends a conversation turn.
import type { TurnView } from "../conversation/transcript";

export const NEXT_PROMPT_TTL_MS = 60_000;

export interface PromptSource {
  threadId: string;
  turnId: string;
  user: string;
  assistant: string;
  userItemId: string;
  finalItemId: string;
  /** 실행기가 턴과 함께 준 제안이다 (#3392). 있으면 Akra 는 후보를 만들지 않는다. */
  native?: string;
}
export interface PromptSnapshot {
  source: PromptSource;
  phase: "offered" | "pending" | "ready";
  expiresAt: number;
  candidate?: string;
  contextToken?: string;
}
export function completedPromptSource(threadId: string, turn: TurnView, acceptedUser: string, native?: string): PromptSource | null {
  // The size and JSON limits protect the generation request. A native suggestion sends none.
  const generates = native === undefined;
  if (turn.status !== "completed" || !acceptedUser.trim()
      || (generates && (acceptedUser.length > 4096 || /^\s*[\[{]/u.test(acceptedUser)))) return null;
  const users = turn.items.filter(item => item.type === "userMessage");
  const user = users[0];
  if (users.length !== 1 || !user || user.content.length !== 1
      || user.content[0]?.type !== "text" || user.content[0].text !== acceptedUser) return null;
  // The Claude host does not tell the phase of its messages: the last one is the answer.
  const final = turn.items.filter(item => item.type === "agentMessage" && (item.phase === "final_answer" || (!generates && !item.phase))).at(-1);
  if (!final || final.type !== "agentMessage" || final.questions?.length || !final.text.trim()
      || (generates && final.text.length > 8192)) return null;
  return { threadId, turnId: turn.id, user: acceptedUser, assistant: final.text, userItemId: user.id, finalItemId: final.id,
    ...(native === undefined ? {} : { native }) };
}

export function matchesPromptSource(source: PromptSource, threadId: string, turn: TurnView | undefined): boolean {
  if (!turn) return false;
  const latest = completedPromptSource(threadId, turn, source.user, source.native);
  return latest !== null && latest.threadId === source.threadId && latest.turnId === source.turnId
    && latest.userItemId === source.userItemId && latest.finalItemId === source.finalItemId
    && latest.user === source.user && latest.assistant === source.assistant;
}
function validCandidate(value: unknown): string | null {
  if (typeof value !== "string" || !value.trim() || [...value].length > 240
      || /[\p{Cc}\p{Cf}\u2028\u2029]/u.test(value.replaceAll("\u200d", ""))
      // 번역 안 함: 모델이 쓴 글에서 비밀을 찾는다
      || /^\s*[\/[{]/u.test(value) || /(?:password|secret|api[_ -]?key|bearer\s|비밀번호|인증키|vault)/iu.test(value)) return null;
  return value.trim();
}
export class NextPromptController {
  private value: PromptSnapshot | null = null;
  private guard: (() => boolean) | null = null;
  private accepting: PromptSnapshot | null = null;
  private expiryTimer: ReturnType<typeof setTimeout> | null = null;
  private readonly listeners = new Set<() => void>();
  constructor(private readonly generate: (source: PromptSource) => Promise<unknown>,
    private readonly now: () => number = () => performance.now(),
    private readonly checkContext?: (contextToken: string) => Promise<boolean>) {}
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
    this.accepting = null;
    if (this.expiryTimer !== null) clearTimeout(this.expiryTimer);
    this.expiryTimer = null;
    if (this.value !== null) this.set(null);
  }
  offer(source: PromptSource): void {
    this.invalidate();
    // No mounted composer means no offer on a later mount/replay.
    if (this.listeners.size) {
      const expiresAt = this.now() + NEXT_PROMPT_TTL_MS;
      this.expiryTimer = setTimeout(() => this.invalidate(), NEXT_PROMPT_TTL_MS);
      this.set({ phase: "offered", source, expiresAt });
    }
  }
  start(offer: PromptSnapshot, guard: () => boolean): void {
    if (this.value !== offer || offer.phase !== "offered") return;
    if (this.now() >= offer.expiresAt || !guard()) { this.invalidate(); return; }
    const pending: PromptSnapshot = { ...offer, phase: "pending" };
    this.guard = guard;
    this.set(pending);
    void this.generate(offer.source).then(value => {
      if (this.value !== pending) return;
      const result = value as { status?: unknown; candidate?: unknown; contextToken?: unknown } | null;
      const candidate = result?.status === "completed" ? validCandidate(result.candidate) : null;
      if (!candidate || this.now() >= pending.expiresAt || !guard()) { this.invalidate(); return; }
      const contextToken = result?.contextToken;
      if (contextToken !== undefined && (typeof contextToken !== "string" || !/^[a-f0-9]{32}$/.test(contextToken))) {
        this.invalidate(); return;
      }
      this.set({ ...pending, phase: "ready", candidate, ...(contextToken === undefined ? {} : { contextToken }) });
    }, () => { if (this.value === pending) this.invalidate(); });
  }
  validate(): boolean {
    if (!this.value || this.now() >= this.value.expiresAt || !this.guard?.()) {
      this.invalidate(); return false;
    }
    return true;
  }
  // Pure predicate for rendering: the same eligibility is checked at acceptance.
  canAccept(ready: PromptSnapshot): boolean {
    return this.value === ready && ready.phase === "ready"
      && this.now() < ready.expiresAt && this.guard?.() === true;
  }
  accept(ready: PromptSnapshot, insert: (candidate: string) => void, hasFocus: () => boolean): boolean {
    if (this.value !== ready || ready.phase !== "ready" || this.accepting === ready) return false;
    const finish = (verified: boolean): boolean => {
      if (this.value !== ready) return false;
      const text = verified && this.canAccept(ready) && hasFocus() ? ready.candidate : undefined;
      this.invalidate();
      if (text === undefined) return false;
      insert(text);
      return true;
    };
    if (!ready.contextToken) return finish(true);
    if (!this.canAccept(ready) || !this.checkContext) return finish(false);
    this.accepting = ready;
    void this.checkContext(ready.contextToken).then(finish, () => finish(false));
    return true;
  }
}
