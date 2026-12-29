// 턴이 끝난 뒤에도 도는 명령이다. 에이전트가 켜 둔 개발 서버 같은 것이다. 입력창 위에 한 줄로 알리고, 여기서 멈춘다.
import { useEffect, useState } from "react";

import { t } from "../../shared/i18n";
import { Icon } from "../design/icons";
import { PopButton } from "../design/PopButton";
import { useDesktopStore } from "../session/desktopStore";
import { refused } from "../session/leftover";
import { outlivingCommands, type RunningCommand, setRunningCommands, useRunningCommands } from "../session/runningCommand";
import { toast } from "../session/uiStore";
import { stepSummary, type StepItem } from "./turnBlocks";

/** 서버는 끝난 것을 알리지 않는다. 도는 명령이 있는 동안에만 다시 읽는다. */
const REREAD_MS = 10_000;

type Read = (threadId: string) => Promise<readonly RunningCommand[]>;

/** 서버가 거절하면 도는 명령이 없는 것이다. 답을 받지 못했으면 앞의 목록을 둔다. */
const refresh = async (threadId: string, read: Read, current = () => true) => {
  const commands = await read(threadId).catch(refused).then((list) => list ?? [], () => null);
  if (commands && current()) setRunningCommands(threadId, commands);
  return commands;
};

const title = ({ command, cwd }: RunningCommand) => stepSummary({ type: "commandExecution", command, cwd, commandActions: [] } as unknown as StepItem);

/** 열린 스레드의 명령을 읽는다. 새 대화 화면이나 현황판을 보는 동안에도 읽는다: 창을 닫기 전에 이 수를 묻는다. */
export function RunningCommandsWatch({ read }: { read: Read }) {
  const threadId = useDesktopStore((state) => state.openThreadId);
  const connected = useDesktopStore((state) => state.connection?.phase === "connected");
  const status = useDesktopStore((state) => state.transcript?.turns.at(-1)?.status);
  useEffect(() => {
    if (!threadId || !connected || !status) return;
    let current = true, timer: number | undefined;
    const look = async () => {
      const commands = await refresh(threadId, read, () => current);
      if (current && commands?.length !== 0) timer = window.setTimeout(() => void look(), REREAD_MS);
    };
    void look();
    return () => { current = false; window.clearTimeout(timer); };
  }, [threadId, connected, status, read]);
  return null;
}

export function RunningCommandsLine({ read, stop }: { read: Read; stop(threadId: string, processId: string): Promise<void> }) {
  const threadId = useDesktopStore((state) => state.openThreadId);
  const turn = useDesktopStore((state) => state.transcript?.turns.at(-1));
  const [stopping, setStopping] = useState<string | null>(null);
  useRunningCommands((state) => state.byThread);
  const commands = threadId ? outlivingCommands(threadId, turn) : [];
  if (!threadId || commands.length === 0) return null;
  const end = async ({ processId }: RunningCommand) => {
    setStopping(processId);
    try { await stop(threadId, processId); }
    catch (error) { toast(t("conversation.commandNotStopped", { reason: error instanceof Error ? error.message : String(error) })); }
    setStopping(null);
    await refresh(threadId, read);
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
