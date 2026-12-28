import { useMemo, useState } from "react";

import { t } from "../../shared/i18n";
import { Icon } from "../design/icons";
import { isRemoteExecution } from "../session/akraExecution";
import { useConversationStore } from "../session/desktopStore";
import { hasLocalFiles } from "../session/localConversation";
import { CommitRow } from "./BranchCommits";
import { DiffCounts } from "./DiffView";
import type { TurnView } from "./transcript";
import { turnCommits } from "./commitOutput";

const SHOWN_COMMITS = 5;

/** 턴이 만든 커밋이다. 한 줄을 펼치면 그 커밋의 변경을 이 PC 의 저장소에서 읽는다. */
export function TurnCommits({ turn }: { readonly turn: TurnView }) {
  const cwd = useConversationStore((state) => state.transcript?.cwd ?? null);
  const local = useConversationStore((state) => hasLocalFiles(state.sourceHost) && !isRemoteExecution(state.transcript?.execution));
  const [all, setAll] = useState(false);
  const commits = useMemo(() => turnCommits(turn.items), [turn.items]);
  if (commits.length === 0 || cwd === null || !local) return null;
  const branches = new Set(commits.map((commit) => commit.branch));
  const folds = commits.length > SHOWN_COMMITS + 1;
  const shown = folds && !all ? commits.slice(0, SHOWN_COMMITS) : commits;
  const sum = (key: "added" | "removed") => commits.reduce((total, commit) => total + commit[key], 0);
  return (
    <div className="changes-card" data-testid="turn-commits">
      <header>
        <Icon name="branch" /><span>{t("conversation.commits", { count: commits.length })}</span>
        <DiffCounts added={sum("added")} removed={sum("removed")} />
        {branches.size === 1 && <code className="turn-commits-branch" title={commits[0]!.branch}>{commits[0]!.branch}</code>}
      </header>
      <div className="diff-file-list">
        {shown.map((commit) => (
          <CommitRow key={commit.sha} cwd={cwd} git={window.akra} commit={{ sha: commit.sha, shortSha: commit.sha.slice(0, 7), subject: commit.subject }}
            meta={<DiffCounts added={commit.added} removed={commit.removed} />} />
        ))}
        {folds && <button type="button" className="ghost diff-fold" aria-expanded={all} onClick={() => setAll(!all)}>
          {all ? t("common.collapse") : t("conversation.moreCommits", { count: commits.length - SHOWN_COMMITS })}
        </button>}
      </div>
    </div>
  );
}
