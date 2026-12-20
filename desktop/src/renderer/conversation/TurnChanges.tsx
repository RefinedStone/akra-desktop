import { useMemo } from "react";
import { formatAkraReference, parseAkraReference } from "../../shared/akraReference";
import { Icon } from "../design/icons";
import { isRemoteExecution } from "../session/akraExecution";
import { openAkraReference } from "../session/akraReferences";
import { useConversationStore } from "../session/desktopStore";
import { openPanel } from "../session/uiStore";
import { type DiffFile, totalCounts, turnDiffSources } from "./diff";
import { DiffCounts, DiffFileView } from "./DiffView";
import type { TurnView } from "./transcript";
import { TurnDiffContext } from "./TurnDiffContext";

function reviewReference(file: DiffFile, cwd: string) {
  const windows = /^[a-z]:[/\\]|^\\\\/i.test(cwd);
  const path = file.movePath ?? file.path;
  const normalized = windows ? path.replaceAll("\\", "/") : path;
  const directory = windows ? cwd.replaceAll("\\", "/") : cwd;
  let end = directory.length;
  while (directory[end - 1] === "/") end -= 1;
  const prefix = `${directory.slice(0, end)}/`;
  const inWorkspace = windows ? normalized.toLowerCase().startsWith(prefix.toLowerCase()) : normalized.startsWith(prefix);
  const absolute = normalized.startsWith("/") || /^[a-z]:/i.test(normalized);
  if (absolute && !inWorkspace) return null;
  const relativePath = inWorkspace ? normalized.slice(prefix.length) : normalized;
  const reference = parseAkraReference(formatAkraReference({ kind: "review", path: relativePath }));
  return reference?.kind === "review" ? reference : null;
}

/** Historical source stays in the conversation's host store, including remote conversations. */
export function TurnChanges({ turn }: { readonly turn: TurnView }) {
  const hostId = useConversationStore(state => state.connection?.endpoint ?? null);
  const threadId = useConversationStore(state => state.transcript?.threadId ?? null);
  // A remote tool host's changes are not this PC's files (plan 38 §5.6): no local scope, no review panel.
  const remote = useConversationStore(state => isRemoteExecution(state.transcript?.execution));
  const cwd = useConversationStore(state => state.transcript?.cwd ?? null);
  const sources = useMemo(() => turnDiffSources(turn.diff, turn.items), [turn.diff, turn.items]);
  const scope = useMemo(() => remote || threadId === null || cwd === null ? null
    : { hostId, threadId, cwd, turnId: turn.id }, [remote, hostId, threadId, cwd, turn.id]);
  if (sources.length === 0) return null;
  const counts = totalCounts(sources.map(source => source.file));
  return <div className="changes-card" data-testid="turn-changes">
    <header>
      <Icon name="diff" /><span>파일 {sources.length}개 변경</span>
      <DiffCounts added={counts.added} removed={counts.removed} />
      {!remote && <button type="button" className="button" onClick={() => openPanel("review")}>변경 검토</button>}
    </header>
    <div className="diff-file-list">
      {sources.map(source => {
        const reference = scope && reviewReference(source.file, scope.cwd);
        return <DiffFileView key={source.origin + ":" + source.file.path} file={source.file} defaultOpen={false}
          context={scope && <TurnDiffContext source={source} scope={scope} />}
          action={reference && <button type="button" className="icon-button" aria-label={`변경 패널에서 ${reference.path} 열기`}
            title="변경 패널에서 열기" onClick={event => { event.preventDefault(); openAkraReference(reference); }}>
            <Icon name="chevronRight" size={13} />
          </button>} />;
      })}
    </div>
  </div>;
}
