import { create } from "zustand";

/** Codex 의 `thread/backgroundTerminals/list` 의 한 줄이다. 실험 API 의 것이라서 생성한 타입에 없다. */
export interface RunningCommand {
  itemId: string;
  processId: string;
  command: string;
  cwd: string;
  /** 떠날 때 돌던 턴이 켰다. 그 턴이 끝나면 지운다. */
  ofTurn?: boolean;
}

/** 이 창이 마지막으로 확인한 도는 명령이다 (스레드마다). 열린 대화는 `RunningCommandsWatch` 가, 떠난 대화는 세션이 읽는다. */
export const useRunningCommands = create<{ byThread: Readonly<Record<string, readonly RunningCommand[]>> }>(() => ({ byThread: {} }));

export function setRunningCommands(threadId: string, commands: readonly RunningCommand[]): void {
  const { [threadId]: before, ...others } = useRunningCommands.getState().byThread;
  if (commands.length > 0) useRunningCommands.setState({ byThread: { ...others, [threadId]: commands } });
  else if (before) useRunningCommands.setState({ byThread: others });
}

interface LastTurn { status: string; items: readonly { id: string }[] }

/** 턴보다 오래 도는 명령이다. 진행 중인 턴이 켠 명령은 그 턴의 단계에 보인다. `turn` 은 열린 대화의 마지막 턴이다. */
export function outlivingCommands(threadId: string, turn: LastTurn | undefined): readonly RunningCommand[] {
  const own = turn?.status === "inProgress" ? turn.items : [];
  return (useRunningCommands.getState().byThread[threadId] ?? []).filter(({ itemId, ofTurn }) => !ofTurn && !own.some((item) => item.id === itemId));
}

/** 대화를 떠난다. 떠난 대화의 턴은 화면이 모르므로, 그 턴이 켠 명령에 표시해 둔다. */
export function leaveRunningCommands(threadId: string, turn: LastTurn | undefined): void {
  const outliving = outlivingCommands(threadId, turn);
  setRunningCommands(threadId, (useRunningCommands.getState().byThread[threadId] ?? []).map((command) => ({ ...command, ofTurn: !outliving.includes(command) })));
}

/** 턴이 끝났다. 그 턴이 켠 명령이 아직 돌면 턴보다 오래 도는 명령이다. */
export function endTurnOfCommands(threadId: string): void {
  setRunningCommands(threadId, (useRunningCommands.getState().byThread[threadId] ?? []).map((command) => ({ ...command, ofTurn: false })));
}
