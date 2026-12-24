// 시안 B 와 C 가 같이 쓰는 조각이다. 비교에만 쓴다: 명령은 보내지 않는다.
import { useState } from "react";

import { useViewingLocation } from "../../../src/renderer/conversation/viewingLocation";
import { Markdown } from "../../../src/renderer/conversation/Markdown";
import { IssueDecisionCards, IssueDecisionHistory } from "../../../src/renderer/kernel/IssueDecisionCards";
import { IssueExecutionTracking } from "../../../src/renderer/kernel/IssueExecutionTracking";
import { IssueInterventions } from "../../../src/renderer/kernel/IssueInterventions";
import { decisionDraftIdentity, EMPTY_ISSUE_DECISION_DRAFT, EMPTY_ISSUE_INTERVENTION_DRAFT, type ReadyIssueDetail } from "../../../src/renderer/kernel/issueInteractions";
import { IssueTriageView } from "../../../src/renderer/kernel/IssueTriageView";
import type { IssueListGroup, IssueListItem } from "../../../src/shared/kernel-protocol/generated";
import { answer } from "../core";

const ask = (type: string, stage: string) => (answer("akra/kernel/query", { query: { type } }, stage) as { result: unknown }).result;
export const listOf = (stage: string) => ask("issues", stage) as { items: IssueListItem[]; groups: IssueListGroup[] };
export const detailOf = (stage: string) => ask("issue", stage) as ReadyIssueDetail;
const noop = async () => {};

export function useViewing(item: IssueListItem | null) {
  useViewingLocation("issues", item && { kind: "issue", provider: item.issue.provider, repositoryId: item.issue.repository_id, issueId: item.issue.issue_id, number: item.presentation.number ?? null });
}

export function Rows({ stage, onOpen }: { stage: string; onOpen(): void }) {
  const { items, groups } = listOf(stage);
  return groups.map((group) => (
    <section className="issues-group" key={group.id}>
      <h3>{group.label}<span>{group.item_indices.length}</span></h3>
      <ul>{group.item_indices.map((index) => (
        <li key={index} className="issues-row" data-testid="issues-row">
          <button type="button" className="issues-title" onClick={onOpen} data-testid="issues-title">{items[index]!.presentation.title}</button>
          <div className="issues-row-facts"><span className="issues-number">#{items[index]!.presentation.number}</span><span className="issues-status">{items[index]!.presentation.status.label}</span></div>
        </li>
      ))}</ul>
    </section>
  ));
}

export function useParts(detail: ReadyIssueDetail) {
  const [draft, setDraft] = useState(EMPTY_ISSUE_DECISION_DRAFT);
  const [intervention, setIntervention] = useState(EMPTY_ISSUE_INTERVENTION_DRAFT);
  const open = detail.open_decisions ?? [];
  const shared = detail.item.current.status === "observed" && detail.item.current.content.kind === "shared" ? detail.item.current.content.shared_copy.body : "";
  return {
    decisions: <IssueDecisionCards decisions={open} asOfUnixMs={detail.as_of_unix_ms} busy={false} onAnswer={noop} drafts={new Map(open.map((each) => [decisionDraftIdentity(each), draft]))} onDraftChange={(_, next) => setDraft(next)} />,
    progress: <><IssueExecutionTracking execution={detail.execution} feedback={detail.feedback} timeline={detail.timeline} onOpenUrl={() => {}} /><IssueDecisionHistory decisions={open} history={detail.decision_history} /></>,
    content: <div className="issues-shared-copy"><Markdown text={shared} /></div>,
    triage: <IssueTriageView triage={detail.item.triage} />,
    control: <IssueInterventions detail={detail} busy={false} draft={intervention} onDraftChange={setIntervention} onIntervene={async () => "unavailable"} onOpenConversation={noop} />,
  };
}
