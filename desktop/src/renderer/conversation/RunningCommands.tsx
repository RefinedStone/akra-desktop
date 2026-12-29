// 턴이 끝난 뒤에도 도는 명령이다. 에이전트가 켜 둔 개발 서버 같은 것이다. 입력창 위에 한 줄로 알리고, 여기서 멈춘다.
import { useEffect, useState } from "react";
import { create } from "zustand";

import { t } from "../../shared/i18n";
import { Icon } from "../design/icons";
import { PopButton } from "../design/PopButton";
import { JsonRpcError } from "../rpc/jsonRpcClient";
import { useDesktopStore } from "../session/desktopStore";
import type { RunningCommand } from "../session/runningCommand";
import { toast } from "../session/uiStore";
import { stepSummary, type StepItem } from "./turnBlocks";

/** 서버는 끝난 것을 알리지 않는다. 도는 명령이 있는 동안에만 다시 읽는다. */
const REREAD_MS = 10_000;

/** 열린 스레드의 것이다. */
export const useRunningCommands = create<{ commands: readonly RunningCommand[] }>(() => ({ commands: [] }));

/** 진행 중인 턴이 켠 명령은 그 턴의 단계에 보인다. 그 밖의 것이 턴보다 오래 도는 명령이다. */
export function outlivingCommands(): readonly RunningCommand[] {
  const { commands } = useRunningCommands.getState(), turn = useDesktopStore.getState().transcript?.turns.at(-1);
  return turn?.status === "inProgress" ? commands.filter(({ itemId }) => !turn.items.some((item) => item.id === itemId)) : commands;
}

const title = ({ command, cwd }: RunningCommand) => stepSummary({ type: "commandExecution", command, cwd, commandActions: [] } as unknown as StepItem);

export function RunningCommandsLine({ read, stop }: { read(threadId: string): Promise<readonly RunningCommand[]>; stop(threadId: string, processId: string): Promise<void> }) {
  const threadId = useDesktopStore((state) => state.openThreadId);
  const connected = useDesktopStore((state) => state.connection?.phase === "connected");
  const turn = useDesktopStore((state) => state.transcript?.turns.at(-1));
  const [reads, setReads] = useState(0);
  const [stopping, setStopping] = useState<string | null>(null);
  useRunningCommands((state) => state.commands);
  const status = turn?.status;
  useEffect(() => {
    if (!threadId || !connected || !status) return;
    let current = true, timer: number | undefined;
    const look = async () => {
      // 서버가 거절하면 알릴 것이 없다. 답을 받지 못했으면 앞의 목록을 두고 다시 묻는다.
      const commands = await read(threadId).catch((error: unknown) => error instanceof JsonRpcError ? [] : null);
      if (!current) return;
      if (commands) useRunningCommands.setState({ commands });
      if (commands?.length !== 0) timer = window.setTimeout(() => void look(), REREAD_MS);
    };
    void look();
    return () => { current = false; window.clearTimeout(timer); };
  }, [threadId, connected, status, reads, read]);
  useEffect(() => () => useRunningCommands.setState({ commands: [] }), [threadId]);

  const commands = outlivingCommands();
  if (!threadId || commands.length === 0) return null;
  const end = async ({ processId }: RunningCommand) => {
    setStopping(processId);
    try { await stop(threadId, processId); }
    catch (error) { toast(t("conversation.commandNotStopped", { reason: error instanceof Error ? error.message : String(error) })); }
    setStopping(null);
    setReads((count) => count + 1);
  };
  return (
    <div className="running-commands" data-testid="running-commands">
      <PopButton testId="running-commands-open" className="subtle-button" title={t("conversation.runningCommandsHint")}
        label={<><Icon name="terminal" size={13} /><span>{t("conversation.runningCommands", { count: commands.length })}</span><code>{title(commands[0]!)}</code></>}>
        {() => <>
          <p>{t("conversation.runningCommandsHint")}</p>
          <ul>{commands.map((command) => (
            <li key={command.processId}>
              <code title={`${command.command}\n${command.cwd}`}>{title(command)}</code>
              <button type="button" className="button" disabled={stopping !== null} onClick={() => void end(command)}>{t("conversation.stopCommand")}</button>
            </li>
          ))}</ul>
        </>}
      </PopButton>
    </div>
  );
}
