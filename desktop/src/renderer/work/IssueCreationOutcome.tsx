// 새 이슈의 쓰기가 끝난 뒤의 화면이다 (plan 55): 만들었는지, 모르는지, 아직 보내지 않았는지를 먼저 답한다. 여기서 다시 보내는 단추는
// 아직 보내지 않은 것이 확실할 때만 있다.
import { useState } from "react";
import { Icon } from "../design/icons";
import { creationNeedsConfirmation, creationRestorePending, type IssueCreationIntent } from "./issueCreation";

export function IssueCreationOutcome({ intent, name, unknownRequest, busy, sharedOnly, onReopen, onRecheck, onConfirm, onRestart, onSharedOnly, onOpenUrl }: {
  intent: IssueCreationIntent;
  name: string;
  /** 요청의 답을 잃었다. 지금 기록을 모르므로 기록을 다시 읽는 것만 허용한다. */
  unknownRequest: boolean;
  busy: boolean;
  /** 보류된 공유본을 지금 정책으로 보낼 수 있는지이다. */
  sharedOnly: "checking" | "allowed" | "policy_changed";
  onReopen(): void;
  onRecheck(): void;
  onConfirm(url: string): void;
  onRestart(acknowledgeUncertain: boolean): void;
  onSharedOnly(): void;
  onOpenUrl(url: string): void;
}) {
  const [url, setUrl] = useState("");
  const [known, setKnown] = useState(false);
  const { created, sharedCopy, state } = intent;
  const restart = (label: string, primary = false) => <button type="button" className={primary ? "button primary" : "button"} disabled={busy}
    onClick={() => onRestart(false)} data-testid="issue-create-restart">{label}</button>;

  if (unknownRequest || creationNeedsConfirmation(intent)) return <>
    <h3><Icon name="alert" size={15} />이슈가 만들어졌는지 모릅니다</h3>
    <p>GitHub 의 답을 확인하지 못했습니다. 두 번 만들지 않으려고 다시 보내지 않았습니다.</p>
    {unknownRequest && state === "prepared" && <p>기록을 읽어서 보내지 않은 것이 확인되면 쓰던 글을 돌려줍니다.</p>}
    {unknownRequest
      ? <button type="button" className="button primary" disabled={busy} onClick={onReopen} data-testid="issue-create-reopen">만든 기록 다시 읽기</button>
      : <>
        <button type="button" className="button primary" disabled={busy} onClick={onRecheck} data-testid="issue-create-recheck">GitHub 에서 확인</button>
        <details data-testid="issue-create-manual"><summary>직접 찾았거나 새로 시작하려면</summary>
          <label className="issue-create-field"><span>만들어진 이슈의 주소</span>
            <input value={url} disabled={busy} placeholder={`https://github.com/${name}/issues/번호`} onChange={(event) => setUrl(event.target.value)} data-testid="issue-create-result-url" /></label>
          <button type="button" className="button" disabled={busy || !url.trim()} onClick={() => onConfirm(url.trim())} data-testid="issue-create-confirm">이 이슈가 맞음</button>
          <label className="issue-create-check"><input type="checkbox" checked={known} disabled={busy} onChange={(event) => setKnown(event.target.checked)} data-testid="issue-create-restart-ack" />이슈가 두 개가 될 수 있음을 압니다.</label>
          <button type="button" className="button" disabled={busy || !known} onClick={() => onRestart(true)} data-testid="issue-create-restart">새 이슈로 다시 쓰기</button>
        </details>
        {sharedCopy && <details><summary>보낸 내용</summary><SharedCopyView copy={sharedCopy} /></details>}
      </>}
  </>;

  if (state === "confirmed") return <>
    <h3><Icon name="check" size={15} />이슈를 만들었습니다{created && `: #${created.locator.number}`}</h3>
    <p>{sharedCopy?.title}</p>
    {creationRestorePending(intent) && <p className="issue-create-warn">가린 글을 되돌릴 연결을 아직 저장하지 못했습니다. 다시 저장해도 이슈를 또 만들지 않습니다.</p>}
    <div className="issue-create-row">
      {created && <button type="button" className="button primary" disabled={busy} onClick={() => onOpenUrl(created.url)} data-testid="issue-create-open-result">GitHub 에서 열기</button>}
      {creationRestorePending(intent) && <button type="button" className="button" disabled={busy} onClick={onRecheck} data-testid="issue-create-recheck">복원 연결 다시 저장</button>}
      {restart("하나 더 만들기")}
    </div>
  </>;

  if (state === "held" || state === "recorded") return <>
    <h3><Icon name="alert" size={15} />이슈를 아직 만들지 않았습니다</h3>
    <p>{state === "held" ? "가린 글을 되돌릴 자료를 저장하지 못해서 보내지 않았습니다." : "보내기 전에 멈췄습니다."} 아래 내용은 고칠 수 없습니다. 가린 글이 있으면 만든 뒤에 되돌릴 수 없습니다.</p>
    {sharedCopy && <SharedCopyView copy={sharedCopy} />}
    {sharedOnly === "policy_changed" && <p className="issue-create-warn" data-testid="issue-create-frozen-policy">그 뒤에 정책이나 템플릿이 바뀌어서 이 내용을 보낼 수 없습니다. 새 이슈로 다시 쓰세요.</p>}
    <div className="issue-create-row">
      {sharedOnly !== "policy_changed" && <button type="button" className="button primary" disabled={busy || sharedOnly !== "allowed"} onClick={onSharedOnly} data-testid="issue-create-shared-only">복원 없이 이 내용으로 만들기</button>}
      {restart("새 이슈로 다시 쓰기", sharedOnly === "policy_changed")}
    </div>
  </>;

  return <><h3>이 이슈의 확인을 끝냈습니다</h3>{restart("새 이슈로 다시 쓰기", true)}</>;
}

export function SharedCopyView({ copy }: { copy: { title: string; body: string } }) {
  return <article className="issue-create-copy" data-testid="issue-create-copy"><h3>{copy.title}</h3><pre>{copy.body}</pre></article>;
}
