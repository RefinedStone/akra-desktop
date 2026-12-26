// 터미널의 Claude Code 가 연 대화의 상태이다. Claude host 는 알림을 보내지 않으므로 주기로 읽는다.
import type { DesktopSession } from "./desktopSession";
import type { DesktopStore } from "./desktopStore";

/** `open` 은 열려 있지만 하는 일이 없는 것이다. 다른 값은 스레드의 표시와 같은 이름이다. */
export type TerminalState = "approval" | "question" | "running" | "open";

const READ_MS = 5_000;

/** Claude Code 2.1.358 이 적는 값이다. `shell` 은 백그라운드 명령만 도는 때이다. 사용자가 연 메뉴(`dialog open`)는 사용자를 기다리는 일이 아니다. */
function terminalState(status: unknown, waitingFor: unknown): TerminalState {
  if (status === "busy" || status === "shell") return "running";
  if (status !== "waiting") return "open";
  if (waitingFor === "permission prompt" || waitingFor === "sandbox request" || waitingFor === "worker request") return "approval";
  return waitingFor === "input needed" || waitingFor === "goal proposal" ? "question" : "open";
}

export function terminalStates(response: unknown): Record<string, TerminalState> {
  const listed = (response as { akraTerminals?: unknown } | null)?.akraTerminals;
  return Object.fromEntries((Array.isArray(listed) ? listed : []).flatMap((entry) =>
    typeof entry?.threadId === "string" ? [[entry.threadId as string, terminalState(entry.status, entry.waitingFor)]] : []));
}

/** 끄는 함수를 돌려준다. */
export function watchClaudeTerminals(store: DesktopStore, session: () => Pick<DesktopSession, "readLoaded" | "reloadThreads"> | undefined): () => void {
  let stopped = false;
  const asked = new Set<string>();
  const read = async () => {
    const response = await session()?.readLoaded();
    if (stopped) return;
    const before = store.getState().terminals;
    const now = terminalStates(response);
    if (JSON.stringify(now) !== JSON.stringify(before)) store.setState({ terminals: now });
    const working = (states: Record<string, TerminalState>, id: string) => (states[id] ?? "open") !== "open";
    const listed = new Set(store.getState().folders.flatMap((folder) => folder.threads.map((thread) => thread.id)));
    const started = Object.keys(now).filter((id) => working(now, id) && !listed.has(id) && !asked.has(id));
    started.forEach((id) => asked.add(id));
    // 방금 시작한 대화는 목록에 없다. 턴이 끝나면 시각과 요약이 바뀐다.
    if (started.length > 0 || Object.keys(before).some((id) => working(before, id) && !working(now, id))) await session()?.reloadThreads();
  };
  let timer: ReturnType<typeof setTimeout> | undefined;
  const loop = () => void read().catch(() => { if (!stopped) store.setState({ terminals: {} }); }).finally(() => { if (!stopped) timer = setTimeout(loop, READ_MS); });
  loop();
  return () => {
    stopped = true;
    clearTimeout(timer);
    store.setState({ terminals: {} });
  };
}
