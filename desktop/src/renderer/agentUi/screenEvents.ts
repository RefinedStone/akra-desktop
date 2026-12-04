// 이 창의 화면 사건을 모은다 (plan 36 §5.6). 모델이 보는 요소(수집기가 내는 요소)와 패널, 패널의 위치만 사건이 된다.
// 그 대화의 턴이 도는 동안만 모으고 턴이 끝나면 버린다. 사건은 턴을 시작하지 않는다. 사용자의 답(AU8)은 사건이 아니다.
import type { UiCallAnswer } from "../../shared/agentUi";
import { useViewingStore } from "../conversation/viewingLocation";
import { takeAgentSelection } from "../session/akraReferences";
import { useUiStore } from "../session/uiStore";
import { useDesktopStore } from "../session/desktopStore";
import { useSettings } from "../session/settingsStore";
import { collectAgentElements, exportedValue, redactUrl, type AgentElement } from "./collector";
import { isAgentFilling } from "./fill";
import { UiEventBuffer } from "./uiEventBuffer";

/** `field_changed` 는 칸마다 이 시간 동안 묶는다. */
export const FIELD_DEBOUNCE_MS = 300;
/** 칸의 값은 snapshot 처럼 짧을 때만 싣는다. 긴 값은 글자 수만 싣고, 모델은 `ui_snapshot {surface}` 로 읽는다. */
const FIELD_VALUE_LIMIT = 120;
const SELECTION_VALUE_LIMIT = 2_048;
const WAIT_MAX_MS = 10_000;

export const uiEvents = new UiEventBuffer();
let activeWatch: symbol | null = null;
let agentDepth = 0;
let screenEpoch = 0;
const epochListeners = new Set<() => void>();

export const screenWatchEpoch = (): number => screenEpoch;
export function subscribeScreenWatchEpoch(listener: () => void): () => void {
  epochListeners.add(listener);
  return () => { epochListeners.delete(listener); };
}

/** Invalidate synchronously, before React effects or a pending wait can run. */
export function invalidateScreenWatch(): void {
  screenEpoch += 1;
  if (activeWatch !== null) {
    activeWatch = null;
    uiEvents.clear();
  }
  for (const listener of epochListeners) listener();
}

export function runningTurnId(state: ReturnType<typeof useDesktopStore.getState>): string | null {
  const last = state.transcript?.turns.at(-1);
  return last?.status === "inProgress" ? last.id : null;
}

useDesktopStore.subscribe((state, previous) => {
  if (state.openThreadId !== previous.openThreadId || runningTurnId(state) !== runningTurnId(previous)) invalidateScreenWatch();
});
useUiStore.subscribe((state, previous) => {
  if (state.view !== previous.view) invalidateScreenWatch();
});
useSettings.subscribe((state, previous) => {
  if (state.agentUi !== previous.agentUi) invalidateScreenWatch();
});

/**
 * 모델의 화면 조작(`ui_open` 의 패널 열기, AU6 누르기)을 이 안에서 한다. 그 사이에 난 사건의 actor 는 `agent` 이다. 사건은
 * 동기로 나므로 store 갱신과 `dispatchEvent` 를 이 함수 안에서 부르면 된다. 채우기(AU5)는 `isAgentFilling()` 으로 안다.
 */
export function asAgent<T>(action: () => T): T {
  agentDepth += 1;
  try {
    return action();
  } finally {
    agentDepth -= 1;
  }
}

const actor = (): "user" | "agent" => agentDepth > 0 || isAgentFilling() ? "agent" : "user";

function bounded(text: string, limit: number): { value?: string; chars?: number } {
  return text.length <= limit && !text.includes("\n") ? { value: text } : { chars: text.length };
}

function fieldValue(element: AgentElement): { value?: string; chars?: number } {
  if (element.secret) return {};
  if (element.checked !== null) return { value: element.checked ? "checked" : "unchecked" };
  return bounded(exportedValue(element) ?? "", FIELD_VALUE_LIMIT);
}

/** 이 창이 사건을 모으기 시작한다. 돌려준 함수가 멈추고 모은 사건을 버린다. */
export function watchScreen(doc: Document = document): () => void {
  const watch = Symbol("screen-watch");
  if (activeWatch !== null) uiEvents.clear();
  activeWatch = watch;
  const pending = new Map<string, ReturnType<typeof setTimeout>>();
  const find = (target: EventTarget | null): AgentElement | null => {
    const node = target as Node | null;
    return node ? collectAgentElements(doc).find((element) => element.element === node || element.element.contains(node)) ?? null : null;
  };
  const changed = (event: Event) => {
    if (activeWatch !== watch) return;
    const found = find(event.target);
    if (found?.kind !== "field") return;
    // 값은 입력 사건 때 읽는다. 묶는 사이 "기존 작업 열기" 등이 같은 이름의 칸을 다른 값으로 바꾸어도, 이 사건은 사용자가
    // 넣은 값을 싣는다.
    const change = { type: "field_changed" as const, actor: actor(), name: found.name, ...fieldValue(found) };
    clearTimeout(pending.get(found.name));
    pending.set(found.name, setTimeout(() => {
      pending.delete(found.name);
      if (activeWatch === watch) uiEvents.push(change);
    }, FIELD_DEBOUNCE_MS));
  };
  const focused = (event: Event) => {
    if (activeWatch !== watch) return;
    const found = find(event.target);
    if (found) uiEvents.push({ type: "focus", actor: actor(), name: found.name });
  };
  const clicked = (event: Event) => {
    if (activeWatch !== watch) return;
    const found = find(event.target);
    if (found?.kind === "action" && !found.disabled) uiEvents.push({ type: "action_invoked", actor: actor(), name: found.name });
  };
  doc.addEventListener("input", changed, true);
  doc.addEventListener("change", changed, true);
  doc.addEventListener("focusin", focused, true);
  doc.addEventListener("click", clicked, true);
  const offPanel = useUiStore.subscribe((state, previous) => {
    if (activeWatch === watch && state.panel !== previous.panel) uiEvents.push({ type: "panel", actor: actor(), name: state.panel ?? "none" });
  });
  const offSelection = useViewingStore.subscribe((state, previous) => {
    if (activeWatch !== watch) return;
    const panel = useUiStore.getState().panel;
    if (!panel || state[panel] === previous[panel]) return;
    const picked = state[panel];
    // 브라우저 위치의 query·fragment·사용자 정보는 내보내지 않는다 (plan §5.3 조건 4). 출처 판정은 원래 위치로 한다.
    const location = picked?.kind === "browser" ? { ...picked, url: redactUrl(picked.url) } : picked;
    // 모델이 `ui_open` 으로 연 위치를 패널이 고른 것이면 agent 이다. 그 출처는 열기 참조를 따라 온다.
    const agent = takeAgentSelection(panel, picked);
    uiEvents.push({ type: "selection", actor: agent ? "agent" : actor(), name: panel, ...(location ? bounded(JSON.stringify(location), SELECTION_VALUE_LIMIT) : {}) });
  });
  return () => {
    doc.removeEventListener("input", changed, true);
    doc.removeEventListener("change", changed, true);
    doc.removeEventListener("focusin", focused, true);
    doc.removeEventListener("click", clicked, true);
    offPanel();
    offSelection();
    for (const timer of pending.values()) clearTimeout(timer);
    if (activeWatch === watch) {
      activeWatch = null;
      uiEvents.clear();
    }
  };
}

/** `ui_wait` 의 답이다. 모으지 않는 동안(턴 밖)은 기다리지 않고 바로 답한다. main 이 예산 안으로 `timeout_ms` 를 줄인다. */
export async function answerWait(args: Readonly<Record<string, unknown>>): Promise<UiCallAnswer> {
  const after = typeof args.after === "number" ? args.after : 0;
  const timeout = typeof args.timeout_ms === "number" ? Math.min(args.timeout_ms, WAIT_MAX_MS) : WAIT_MAX_MS;
  const watch = activeWatch;
  const epoch = screenEpoch;
  const read = watch ? await uiEvents.wait(after, timeout) : uiEvents.read(after);
  // A delayed response belongs to the old turn, not to a newly watched turn.
  if (watch !== activeWatch || epoch !== screenEpoch) return { status: "done", text: JSON.stringify({ events: [], cursor: read.cursor, resync: true, watching: false }) };
  return { status: "done", text: JSON.stringify({ ...read, watching: watch !== null }) };
}
