/** Window-memory reservations owned by one DesktopSession (one host). */
import { isDefiniteRejection, JsonRpcError } from "../rpc/jsonRpcClient";
import { GOAL_WORK_IN_PROGRESS } from "./goalControl";

type QueuedInputState = "queued" | "sending" | "unknown";
export interface PreparedAttachment {
  wire: string;
  beforeSend(id: number): void;
  accepted(turnId: string): void;
  /** 접수한 턴이 없다. `error` 가 서버의 답이면 거절된 것이고, 아니면 결과를 모른다. */
  failed(error?: unknown): void;
}
export interface QueuedAttachment {
  scope: string;
  prepare(signal: AbortSignal): Promise<PreparedAttachment>;
}
export interface QueuedInput {
  id: string;
  text: string;
  /** Data URLs, sent with the text. */
  images: readonly string[];
  state: QueuedInputState;
  attachment?: QueuedAttachment;
  /** Unsaved edit. The queue stops at this entry until the user saves or cancels it. */
  editing?: string;
}
export interface NextTurnQueueState {
  items: readonly QueuedInput[];
  waitingTurnId: string | null;
  paused: string | null;
  attachmentNotice?: { scope: string; message: string };
}
const EMPTY: NextTurnQueueState = { items: [], waitingTurnId: null, paused: null };
export const QUEUED_INPUT_TIMEOUT_MS = 20_000;
const MAX_ITEMS = 20;
const MAX_TEXT = 32_000;
type TerminalStatus = "completed" | "failed" | "interrupted";

export class NextTurnQueue {
  private readonly states = new Map<string, NextTurnQueueState>();
  private readonly listeners = new Set<() => void>();
  private readonly inFlight = new Map<string, { readonly id: string; readonly controller: AbortController }>();
  private readonly terminals = new Map<string, TerminalStatus>();
  /** 예약마다의 순서이다. 지운 예약의 순서도 남겨서, 여러 개를 어떤 차례로 되돌려도 처음 순서가 된다. */
  private readonly order = new Map<string, number>();
  private serial = 0;
  private reservations = 0;
  // Includes paused unsent rows; neither an in-flight send nor an unknown result is unsent.
  reservationCount(): number { return this.reservations; }
  private disposed = false;

  constructor(
    private readonly send: (threadId: string, text: string, beforeSend: ((id: number) => void) | undefined, images: readonly string[]) => Promise<string>,
    private readonly canDispatch: (threadId: string) => boolean,
    private readonly preflight: (threadId: string) => string | null = () => null,
  ) {}

  snapshot = (threadId: string): NextTurnQueueState => this.states.get(threadId) ?? EMPTY;
  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };
  hasInFlight(threadId: string): boolean { return this.inFlight.has(threadId); }

  started(threadId: string, turnId: string): void {
    const state = this.snapshot(threadId);
    const terminal = this.terminals.get(this.key(threadId, turnId));
    this.set(threadId, { ...state, waitingTurnId: terminal ? null : turnId,
      paused: terminal && terminal !== "completed" ? "턴이 중단되거나 실패해 예약을 멈췄습니다." : state.paused });
  }

  enqueue(threadId: string, text: string, activeTurnId: string | null, attachment?: QueuedAttachment, images: readonly string[] = []): void {
    const trimmed = attachment ? text : this.validText(text, images);
    const state = this.snapshot(threadId);
    if (attachment && state.items.some(item => item.attachment?.scope === attachment.scope)) {
      throw new Error("이 초안의 기존 예약을 확인하거나 취소하세요.");
    }
    if (state.items.length >= MAX_ITEMS) throw new Error("예약은 대화마다 20개까지 추가할 수 있습니다.");
    // Without reservations, the stored turn can have ended while disconnected. Only the caller knows the running turn.
    const waiting = (state.items.length ? state.waitingTurnId : null) ?? activeTurnId;
    const completed = waiting && this.terminals.get(this.key(threadId, waiting));
    const id = String(++this.serial);
    this.order.set(id, this.serial);
    this.set(threadId, {
      ...state,
      ...(attachment && { attachmentNotice: undefined }),
      items: [...state.items, { id, text: trimmed, images, state: "queued", ...(attachment && { attachment }) }],
      waitingTurnId: completed ? null : waiting,
      paused: (state.items.length ? state.paused : null) ?? (completed && completed !== "completed" ? "턴이 중단되거나 실패해 예약을 멈췄습니다." : null),
    });
    void this.drain(threadId);
  }

  /** Keeps the unsaved text of an open edit; null cancels the edit. */
  setEditing(threadId: string, id: string, editing: string | null): void {
    this.change(threadId, id, { editing: editing ?? undefined });
  }

  edit(threadId: string, id: string, text: string): void {
    const images = this.snapshot(threadId).items.find((item) => item.id === id)?.images;
    this.change(threadId, id, { text: this.validText(text, images), editing: undefined });
  }

  private change(threadId: string, id: string, value: Partial<QueuedInput>): void {
    const state = this.snapshot(threadId);
    this.set(threadId, { ...state, items: state.items.map((item) => item.id === id && item.state === "queued" && !item.attachment ? { ...item, ...value } : item) });
    void this.drain(threadId);
  }

  remove(threadId: string, id: string): void {
    const state = this.snapshot(threadId);
    if (state.items.some((item) => item.id === id && item.state === "sending")) return;
    const active = this.inFlight.get(threadId);
    if (active?.id === id) {
      this.inFlight.delete(threadId);
      active.controller.abort();
    }
    this.set(threadId, { ...state, items: state.items.filter((item) => item.id !== id) });
    if (active?.id === id) void this.drain(threadId);
  }

  /** 지운 예약을 제자리에 돌려놓는다. 그사이에 턴이 끝났으면 바로 보내지 않고 사람이 계속하기를 기다린다. 끝난 연결의 목록이면 false 이다. */
  restore(threadId: string, item: QueuedInput): boolean {
    if (this.disposed) return false;
    const state = this.snapshot(threadId);
    // 보내는 중이거나 결과를 모르는 항목의 앞에는 넣지 않는다.
    const order = this.order.get(item.id)!;
    const at = state.items.findLastIndex(({ id, state }) => state !== "queued" || this.order.get(id)! < order) + 1;
    this.set(threadId, { ...state, items: state.items.toSpliced(at, 0, item),
      paused: state.paused ?? (state.waitingTurnId ? null : "되돌린 예약입니다. 보내려면 계속하세요.") });
    return true;
  }

  move(threadId: string, id: string, direction: -1 | 1): void {
    const state = this.snapshot(threadId);
    const items = [...state.items];
    const index = items.findIndex((item) => item.id === id);
    const other = index + direction;
    if (index < 0 || other < 0 || other >= items.length || items[index]?.state !== "queued" || items[other]?.state !== "queued") return;
    const [moved, passed] = [items[index]!, items[other]!];
    [items[index], items[other]] = [passed, moved];
    const [from, to] = [this.order.get(moved.id)!, this.order.get(passed.id)!];
    this.order.set(moved.id, to).set(passed.id, from);
    this.set(threadId, { ...state, items });
    void this.drain(threadId);
  }

  pause(threadId: string, reason: string): void {
    const state = this.snapshot(threadId);
    if (state.items.length || state.waitingTurnId) this.set(threadId, { ...state, paused: reason });
  }

  pauseAll(reason: string): void {
    for (const threadId of this.states.keys()) this.pause(threadId, reason);
  }

  resume(threadId: string, activeTurnId: string | null): void {
    const state = this.snapshot(threadId);
    if (state.items.some((item) => item.state === "unknown")) {
      throw new Error("결과 불명인 입력은 대화 기록을 확인하고 목록에서 지운 뒤 계속하세요. 자동으로 다시 보내지 않습니다.");
    }
    if (!this.canDispatch(threadId)) throw new Error("현재 대화가 연결되고 쓰기 가능할 때 예약을 계속할 수 있습니다.");
    // Explicit continuation may precede the frame that removes a terminal turn.
    const terminal = activeTurnId !== null && this.terminals.has(this.key(threadId, activeTurnId));
    this.set(threadId, { ...state, paused: null, waitingTurnId: terminal ? null : activeTurnId });
    void this.drain(threadId);
  }

  terminal(threadId: string, turnId: string, status: TerminalStatus, goalManaged = false): void {
    this.terminals.set(this.key(threadId, turnId), status);
    if (this.terminals.size > 100) this.terminals.delete(this.terminals.keys().next().value!);
    const state = this.snapshot(threadId);
    if (state.waitingTurnId !== turnId) return;
    const goalPause = goalManaged ? "목표 작업이 끝난 뒤 수동 예약을 계속하세요." : null;
    this.set(threadId, { ...state, waitingTurnId: null,
      paused: status === "completed" ? state.paused ?? goalPause : "턴이 중단되거나 실패해 예약을 멈췄습니다. 확인 후 계속하세요." });
    void this.drain(threadId);
  }

  /** 보내지 않은 글을 목록에서 꺼낸다. 이 창이 그 host 에 더 보내지 못할 때 초안으로 돌려놓는다. */
  takeQueued(): { threadId: string; text: string; images: readonly string[] }[] {
    return [...this.states].flatMap(([threadId, state]) => {
      const queued = state.items.filter((item) => item.state === "queued" && !item.attachment);
      if (queued.length > 0) this.set(threadId, { ...state, items: state.items.filter((item) => !queued.includes(item)) });
      // 이미지가 있으면 글이 없어도 된다. 그때 비운 글은 사람이 지운 것이다.
      return queued.map(({ editing, text, images }) => ({ threadId, text: images.length > 0 ? editing ?? text : editing || text, images }));
    });
  }

  dispose(): void {
    this.disposed = true;
    for (const active of this.inFlight.values()) active.controller.abort();
    this.inFlight.clear();
    this.states.clear();
    this.reservations = 0;
    this.terminals.clear();
    this.order.clear();
    this.listeners.clear();
  }

  private async drain(threadId: string): Promise<void> {
    const state = this.snapshot(threadId);
    const item = state.items[0];
    if (this.disposed || this.inFlight.has(threadId) || state.paused || state.waitingTurnId || item?.state !== "queued" || item.editing !== undefined || !this.canDispatch(threadId)) return;
    const refusal = this.preflight(threadId);
    if (refusal) { this.set(threadId, { ...state, paused: refusal }); return; }
    const active = { id: item.id, controller: new AbortController() };
    this.inFlight.set(threadId, active);
    let timer: ReturnType<typeof setTimeout> | undefined;
    let submitted = false;
    try {
      const prepared = item.attachment ? await item.attachment.prepare(active.controller.signal) : undefined;
      const ready = this.snapshot(threadId);
      if (active.controller.signal.aborted || ready.items[0] !== item || ready.paused || ready.waitingTurnId || !this.canDispatch(threadId)) return;
      const changed = prepared && this.preflight(threadId);
      if (changed) { this.set(threadId, { ...ready, paused: changed }); return; }
      this.set(threadId, { ...ready, items: ready.items.map((value) => value.id === item.id ? { ...value, state: "sending" } : value) });
      const request = this.send(threadId, prepared?.wire ?? item.text, prepared && (id => {
        prepared.beforeSend(id);
        submitted = true;
      }), item.images);
      if (prepared) void request.then(turnId => {
        if (turnId) prepared.accepted(turnId);
        else prepared.failed();
      }, error => prepared.failed(error)).catch(() => { /* The durable unknown state remains if a late update cannot be stored. */ });
      const turnId = await Promise.race([
        request,
        new Promise<never>((_, reject) => { timer = setTimeout(() => reject(new Error("응답 대기 시간이 지났습니다.")), QUEUED_INPUT_TIMEOUT_MS); }),
      ]);
      if (!turnId) throw new Error("실행한 턴을 확인하지 못했습니다.");
      if (this.disposed) return;
      const current = this.snapshot(threadId);
      const terminal = this.terminals.get(this.key(threadId, turnId));
      this.set(threadId, { ...current,
        items: current.items.filter((value) => value.id !== item.id),
        waitingTurnId: terminal ? null : turnId,
        paused: terminal && terminal !== "completed" ? "턴이 중단되거나 실패해 예약을 멈췄습니다." : current.paused,
      });
    } catch (error) {
      if (!active.controller.signal.aborted) {
        const current = this.snapshot(threadId);
        // 서버가 실행하지 않은 것이 분명하다. 이유를 보이고 예약을 그대로 둔다.
        if ((error instanceof JsonRpcError && error.code === GOAL_WORK_IN_PROGRESS) || (!item.attachment && isDefiniteRejection(error))) {
          this.set(threadId, { ...current,
            items: current.items.map(value => value.id === item.id ? { ...value, state: "queued" } : value),
            paused: error.message,
          });
          return;
        }
        if (item.attachment && (!submitted || error instanceof JsonRpcError)) {
          if (!current.items.some(value => value.id === item.id)) return;
          const message = `첨부 예약을 보내지 않았습니다. 초안을 보존했습니다: ${error instanceof Error ? error.message : String(error)}`;
          this.set(threadId, { ...current, items: current.items.filter(value => value.id !== item.id),
            paused: "첨부 예약 검토 후 계속하세요.", attachmentNotice: { scope: item.attachment.scope, message } });
          return;
        }
        this.set(threadId, { ...current,
          items: current.items.map((value) => value.id === item.id ? { ...value, state: "unknown" } : value),
          paused: "전송 결과를 확인하지 못했습니다. 대화 기록을 확인하세요. 자동으로 다시 보내지 않습니다.",
        });
      }
    } finally {
      if (timer !== undefined) clearTimeout(timer);
      if (this.inFlight.get(threadId) === active) {
        this.inFlight.delete(threadId);
        // A reordered item may have become the first reservation during preflight.
        if (this.snapshot(threadId).items[0]?.id !== item.id) void this.drain(threadId);
      }
    }
    // A terminal notification may arrive before the start response. Only continue
    // after that response is correlated, and never on a duplicate terminal alone.
    void this.drain(threadId);
  }

  private validText(text: string, images: readonly string[] = []): string {
    const value = text.trim();
    if ((!value && images.length === 0) || value.length > MAX_TEXT) throw new Error("예약 입력은 1~32,000자로 작성하세요.");
    return value;
  }
  private key(threadId: string, turnId: string): string { return JSON.stringify([threadId, turnId]); }
  private set(threadId: string, state: NextTurnQueueState): void {
    if (this.disposed) return;
    const count = (items: readonly QueuedInput[]) => items.filter(item => item.state === "queued").length;
    this.reservations += count(state.items) - count(this.snapshot(threadId).items);
    this.states.set(threadId, state);
    for (const listener of this.listeners) listener();
  }
}
