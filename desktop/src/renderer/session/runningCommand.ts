import { create } from "zustand";

/** Codex 의 `thread/backgroundTerminals/list` 의 한 줄이다. 실험 API 의 것이라서 생성한 타입에 없다. */
export interface RunningCommand {
  itemId: string;
  processId: string;
  command: string;
  cwd: string;
}

/** 이 창이 마지막으로 확인한 도는 명령이다 (스레드마다). 열린 대화는 `RunningCommandsWatch` 가, 떠난 대화는 세션이 읽는다. */
export const useRunningCommands = create<{ byThread: Readonly<Record<string, readonly RunningCommand[]>> }>(() => ({ byThread: {} }));

export function setRunningCommands(threadId: string, commands: readonly RunningCommand[]): void {
  const { [threadId]: before, ...others } = useRunningCommands.getState().byThread;
  if (commands.length > 0) useRunningCommands.setState({ byThread: { ...others, [threadId]: commands } });
  else if (before) useRunningCommands.setState({ byThread: others });
}

/** 턴보다 오래 도는 명령이다. 진행 중인 턴이 켠 명령은 그 턴의 단계에 보인다. */
export function outlivingCommands(threadId: string, turn: { status: string; items: readonly { id: string }[] } | undefined): readonly RunningCommand[] {
  const commands = useRunningCommands.getState().byThread[threadId] ?? [];
  return turn?.status === "inProgress" ? commands.filter(({ itemId }) => !turn.items.some((item) => item.id === itemId)) : commands;
}
