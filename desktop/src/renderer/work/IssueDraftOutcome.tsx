// 이슈를 고쳐 보낸 뒤의 화면이다 (plan 55 의 모양): 게시했는지, 모르는지, 보내지 않았는지를 먼저 답한다. 답이 정해질 때까지 쓰기 칸은
// 보이지 않는다. 쓰던 글은 패널이 가지고 있다.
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
      <h3><Icon name="check" size={15} />{name} 에 게시했습니다</h3>
      <p>지금 이슈의 글이 확인한 내용과 같습니다.</p>
      <div className="issue-create-row">{action("닫기", onClose, "issue-draft-done", true)}{action("계속 고치기", onContinue, "issue-draft-continue")}</div>
    </>;
    case "needs_confirmation": return <>
      <h3><Icon name="alert" size={15} />게시했는지 모릅니다</h3>
      <p>보낸 요청의 답을 확인하지 못했습니다. 자동으로 다시 보내지 않습니다. 확인을 그만두면 쓰던 글로 돌아갑니다.</p>
      <div className="issue-create-row">{action("지금 이슈를 읽어 확인", onRecheck, "issue-draft-recheck", true)}{action("확인 그만두기", () => onAbandon(status.intentId), "issue-draft-abandon")}</div>
    </>;
    case "unread": return <>
      <h3><Icon name="alert" size={15} />게시했는지 모릅니다</h3>
      <p>답을 받지 못했고 게시 기록도 읽지 못했습니다. 다시 보내지 않습니다. 연결을 확인하고 기록을 다시 읽으세요.</p>
      <div className="issue-create-row">{action("기록 다시 읽기", onReadAgain, "issue-draft-read-again", true)}</div>
    </>;
    case "external_change": return <>
      <h3><Icon name="alert" size={15} />쓰는 동안 이슈가 바뀌었습니다</h3>
      <p>다른 곳에서 고친 글이 있어서 보내지 않았습니다.</p>
      <div className="issue-create-row">{action("바뀐 글을 보며 이어서 고치기", onReload, "issue-draft-reload", true)}{action("내 글을 버리고 바뀐 글로 시작", onDiscard, "issue-draft-discard")}</div>
    </>;
    case "held": return <>
      <h3><Icon name="alert" size={15} />아직 게시하지 않았습니다</h3>
      <p>가린 글을 되돌릴 자료를 저장하지 못해서 보내지 않았습니다. 그대로 게시하면 가린 글을 되돌릴 수 없습니다.</p>
      <div className="issue-create-row">{action("복원 없이 이 내용으로 게시", onSharedOnly, "issue-draft-shared-only", true)}{action("고치기", onBack, "issue-draft-held-back")}</div>
    </>;
  }
}
