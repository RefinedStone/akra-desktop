// 답이 참고한 기억이다. Codex 는 `CODEX_HOME/memories` 의 어느 줄을 썼는지 답과 함께 준다. 틀린 기억을 사람이 찾아 고칠 수 있다.
import { useContext, useState } from "react";

import { t } from "../../shared/i18n";
import type { ThreadItem } from "../../shared/protocol/generated/v2/ThreadItem";
import { useConversationStore } from "../session/desktopStore";
import { AnswerFilesContext } from "./answerFile";
import { FileLink } from "./AnswerMedia";

/** 턴의 아래 줄에 놓인다. 목록은 그 줄 아래로 펼친다. */
export function AnswerMemory({ items }: { items: readonly ThreadItem[] }) {
  const [open, setOpen] = useState(false);
  const local = useContext(AnswerFilesContext);
  const codexHome = useConversationStore((state) => state.codexHome);
  const entries = items.flatMap((item) => item.type === "agentMessage" ? item.memoryCitation?.entries ?? [] : []);
  if (entries.length === 0) return null;
  return (
    <>
      <button type="button" className="turn-memory-toggle" aria-expanded={open} onClick={() => setOpen(!open)} data-testid="answer-memory-toggle">{t("conversation.memories", { count: entries.length })}</button>
      {open && (
        <ul className="turn-memory" data-testid="answer-memory">
          {entries.map(({ path, lineStart, lineEnd, note }, index) => {
            const name = path.split("/").at(-1)!;
            const place = lineStart === lineEnd ? t("conversation.memoryLine", { name, line: lineStart }) : t("conversation.memoryLines", { name, start: lineStart, end: lineEnd });
            return (
              <li key={index}>
                {note && <span>{note}</span>}
                {local && codexHome
                  ? <FileLink folder={local.folder} files={local.files} file={{ path: `${codexHome}/memories/${path}`, line: lineStart }}>{place}</FileLink>
                  : <span className="muted" title={path}>{place}</span>}
              </li>
            );
          })}
        </ul>
      )}
    </>
  );
}
