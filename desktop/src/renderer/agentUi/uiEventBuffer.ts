// 화면 사건의 버퍼이다 (plan 36 §5.6). 창마다 하나이고 256개까지 둔다. 사건은 잃어도 되는 정보이다: 넘치면 오래된
// 것부터 버리고, 그 뒤에 읽는 쪽에 `resync` 를 알린다. 번호(cursor)는 턴이 바뀌어도 이어진다.

export type UiEventType = "field_changed" | "focus" | "selection" | "action_invoked" | "panel";

export interface UiEvent {
  readonly seq: number;
  readonly type: UiEventType;
  readonly actor: "user" | "agent";
  /** 요소의 고정 이름(`surface/field`), 패널 id, 또는 위치를 알린 패널이다. */
  readonly name: string;
  /** 짧은 값이다. 비밀 칸은 없다. 긴 값은 `chars` 만 있다. */
  readonly value?: string;
  readonly chars?: number;
}

export interface UiEventRead {
  readonly events: readonly UiEvent[];
  readonly cursor: number;
  readonly resync: boolean;
}

export const UI_EVENT_LIMIT = 256;
/** 답 글의 최대 길이이다. main 이 받는 답(65,536자)보다 작다. 넘는 사건은 다음 `ui_wait` 가 읽는다. */
const READ_TEXT_LIMIT = 60_000;

/**
 * 버퍼마다 다른 시작 번호이다. 창을 다시 불러오거나 같은 대화를 보이는 다른 창으로 대상이 바뀌면, 지난 cursor 가 새 버퍼의
 * 번호 범위 밖이라 `resync` 를 받는다. 두 버퍼가 같은 시작을 고를 확률은 2^-32 이고, 다르면 백만 개 넘게 쌓여야 겹친다.
 */
const randomBase = () => Math.floor(Math.random() * 2 ** 32) * 2 ** 20;

export class UiEventBuffer {
  private events: UiEvent[] = [];
  private seq: number;
  /** 이 번호까지의 사건은 버렸다. 이보다 앞의 cursor 로 읽으면 `resync` 이다. */
  private droppedThrough: number;
  private readonly waiters = new Set<() => void>();
  private generation = 0;

  constructor(private readonly base = randomBase()) {
    this.seq = base;
    this.droppedThrough = base;
  }

  push(event: Omit<UiEvent, "seq">): void {
    this.events.push({ ...event, seq: ++this.seq });
    if (this.events.length > UI_EVENT_LIMIT) this.droppedThrough = this.events.shift()!.seq;
    for (const wake of [...this.waiters]) wake();
  }

  /** 턴이 끝났다. 모은 사건을 버린다. 번호는 이어지므로 지난 cursor 는 `resync` 를 받는다. */
  clear(): void {
    this.generation += 1;
    this.droppedThrough = this.seq;
    this.events = [];
    // 기다리던 `ui_wait` 는 턴이 끝났으니 바로 답한다.
    for (const wake of [...this.waiters]) wake();
  }

  /**
   * `after` 뒤의 사건이다. `after` 가 0 이면 이 버퍼의 처음부터 읽는다. 버린 사건이 있었거나 이 버퍼의 번호가 아닌
   * cursor(다른 창, 다시 불러온 창)면 `resync` 이다.
   */
  read(after: number): UiEventRead {
    const from = after === 0 ? this.base : after;
    const resync = from < this.droppedThrough || from > this.seq;
    const events: UiEvent[] = [];
    let size = 0;
    let cursor = this.seq;
    for (const event of this.events) {
      if (event.seq <= from) continue;
      size += JSON.stringify(event).length + 1;
      if (size > READ_TEXT_LIMIT) {
        cursor = events.at(-1)?.seq ?? from;
        break;
      }
      events.push(event);
    }
    return { events, cursor, resync };
  }

  /** 새 사건이 있으면 바로, 없으면 사건이 오거나 `timeoutMs` 가 지날 때 읽는다. */
  async wait(after: number, timeoutMs: number): Promise<UiEventRead> {
    const generation = this.generation;
    if (this.seq === (after === 0 ? this.base : after) && timeoutMs > 0) {
      await new Promise<void>((resolve) => {
        const done = () => {
          clearTimeout(timer);
          this.waiters.delete(done);
          resolve();
        };
        const timer = setTimeout(done, timeoutMs);
        this.waiters.add(done);
      });
    }
    // A waiter from a completed turn must not read the next turn, even if it
    // starts before this promise resumes.
    if (generation !== this.generation) return { events: [], cursor: this.seq, resync: true };
    return this.read(after);
  }
}
