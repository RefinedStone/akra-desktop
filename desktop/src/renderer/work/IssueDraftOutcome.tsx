// 이슈를 고쳐 보낸 뒤의 화면이다 (plan 55 의 모양): 게시했는지, 모르는지, 보내지 않았는지를 먼저 답한다. 답이 정해질 때까지 쓰기 칸은
// 보이지 않는다. 쓰던 글은 패널이 가지고 있다.
import { t } from "../../shared/i18n";
import { Icon } from "../design/icons";
import type { IssuePublishStatus } from "./issueDraft";

/** `unread` 는 답을 잃고 기록도 읽지 못한 것이다. 게시했을 수 있으므로 다시 읽기만 한다. */
export type IssueDraftOutcomeStatus = Exclude<IssuePublishStatus, { kind: "refused" }> | { kind: "unread" };

export function IssueDraftOutcome({ status, name, busy, onClose, onContinue, onRecheck, onReadAgain, onAbandon, onReload, onDiscard, onSharedOnly, onBack }: {
  status: IssueDraftOutcomeStatus;
  name: string;
  busy: boolean;
  onClose(): void;
  onContinue(): void;
  onRecheck(): void;
  onReadAgain(): void;
  onAbandon(intentId: string): void;
  onReload(): void;
  onDiscard(): void;
  onSharedOnly(): void;
  onBack(): void;
}) {
  const action = (label: string, onClick: () => void, testId: string, primary = false) =>
    <button type="button" className={primary ? "button primary" : "button"} disabled={busy} onClick={onClick} data-testid={testId}>{label}</button>;
  switch (status.kind) {
    case "confirmed": return <>
      <h3><Icon name="check" size={15} />{t("work.publishedTo", { repository: name })}</h3>
      <p>{t("work.publishedSame")}</p>
      <div className="issue-create-row">{action(t("common.close"), onClose, "issue-draft-done", true)}{action(t("work.keepEditing"), onContinue, "issue-draft-continue")}</div>
    </>;
    case "needs_confirmation": return <>
      <h3><Icon name="alert" size={15} />{t("work.publishUnknown")}</h3>
      <p>{t("work.publishUnknownWhy")}</p>
      <div className="issue-create-row">{action(t("work.readIssueCheck"), onRecheck, "issue-draft-recheck", true)}{action(t("work.stopChecking"), () => onAbandon(status.intentId), "issue-draft-abandon")}</div>
    </>;
    case "unread": return <>
      <h3><Icon name="alert" size={15} />{t("work.publishUnknown")}</h3>
      <p>{t("work.publishNoRecord")}</p>
      <div className="issue-create-row">{action(t("work.readRecord"), onReadAgain, "issue-draft-read-again", true)}</div>
    </>;
    case "external_change": return <>
      <h3><Icon name="alert" size={15} />{t("work.issueChanged")}</h3>
      <p>{t("work.issueChangedWhy")}</p>
      <div className="issue-create-row">{action(t("work.continueWithChange"), onReload, "issue-draft-reload", true)}{action(t("work.dropMine"), onDiscard, "issue-draft-discard")}</div>
    </>;
    case "held": return <>
      <h3><Icon name="alert" size={15} />{t("work.notPublishedYet")}</h3>
      <p>{t("work.publishHeld")}</p>
      <div className="issue-create-row">{action(t("work.publishWithoutRestore"), onSharedOnly, "issue-draft-shared-only", true)}{action(t("work.revise"), onBack, "issue-draft-held-back")}</div>
    </>;
  }
}
