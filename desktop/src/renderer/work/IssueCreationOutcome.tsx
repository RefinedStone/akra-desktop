// 새 이슈의 쓰기가 끝난 뒤의 화면이다 (plan 55): 만들었는지, 모르는지, 아직 보내지 않았는지를 먼저 답한다. 여기서 다시 보내는 단추는
// 아직 보내지 않은 것이 확실할 때만 있다.
import { useState } from "react";
import { t } from "../../shared/i18n";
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
    <h3><Icon name="alert" size={15} />{t("work.creationUnknown")}</h3>
    <p>{t("work.creationUnknownWhy")}</p>
    {unknownRequest && state === "prepared" && <p>{t("work.creationReturns")}</p>}
    {unknownRequest
      ? <button type="button" className="button primary" disabled={busy} onClick={onReopen} data-testid="issue-create-reopen">{t("work.readRecordAgain")}</button>
      : <>
        <button type="button" className="button primary" disabled={busy} onClick={onRecheck} data-testid="issue-create-recheck">{t("work.checkOnGithub")}</button>
        <details data-testid="issue-create-manual"><summary>{t("work.foundOrRestart")}</summary>
          <label className="issue-create-field"><span>{t("work.createdAddress")}</span>
            <input value={url} disabled={busy} placeholder={t("work.createdExample", { repository: name })} onChange={(event) => setUrl(event.target.value)} data-testid="issue-create-result-url" /></label>
          <button type="button" className="button" disabled={busy || !url.trim()} onClick={() => onConfirm(url.trim())} data-testid="issue-create-confirm">{t("work.thisIsIt")}</button>
          <label className="issue-create-check"><input type="checkbox" checked={known} disabled={busy} onChange={(event) => setKnown(event.target.checked)} data-testid="issue-create-restart-ack" />{t("work.mayDuplicate")}</label>
          <button type="button" className="button" disabled={busy || !known} onClick={() => onRestart(true)} data-testid="issue-create-restart">{t("work.writeAgain")}</button>
        </details>
        {sharedCopy && <details><summary>{t("work.sentContent")}</summary><SharedCopyView copy={sharedCopy} /></details>}
      </>}
  </>;

  if (state === "confirmed") return <>
    <h3><Icon name="check" size={15} />{created ? t("work.createdNumber", { number: created.locator.number }) : t("work.created")}</h3>
    <p>{sharedCopy?.title}</p>
    {creationRestorePending(intent) && <p className="issue-create-warn">{t("work.restoreLinkMissing")}</p>}
    <div className="issue-create-row">
      {created && <button type="button" className="button primary" disabled={busy} onClick={() => onOpenUrl(created.url)} data-testid="issue-create-open-result">{t("work.openOnGithub")}</button>}
      {creationRestorePending(intent) && <button type="button" className="button" disabled={busy} onClick={onRecheck} data-testid="issue-create-recheck">{t("work.saveRestoreLink")}</button>}
      {restart(t("work.createAnother"))}
    </div>
  </>;

  if (state === "held" || state === "recorded") return <>
    <h3><Icon name="alert" size={15} />{t("work.notCreatedYet")}</h3>
    <p>{state === "held" ? t("work.heldNoRestore") : t("work.stoppedBefore")} {t("work.frozenHint")}</p>
    {sharedCopy && <SharedCopyView copy={sharedCopy} />}
    {sharedOnly === "policy_changed" && <p className="issue-create-warn" data-testid="issue-create-frozen-policy">{t("work.frozenPolicy")}</p>}
    <div className="issue-create-row">
      {sharedOnly !== "policy_changed" && <button type="button" className="button primary" disabled={busy || sharedOnly !== "allowed"} onClick={onSharedOnly} data-testid="issue-create-shared-only">{t("work.createWithoutRestore")}</button>}
      {restart(t("work.writeAgain"), sharedOnly === "policy_changed")}
    </div>
  </>;

  return <><h3>{t("work.creationClosed")}</h3>{restart(t("work.writeAgain"), true)}</>;
}

export function SharedCopyView({ copy }: { copy: { title: string; body: string } }) {
  return <article className="issue-create-copy" data-testid="issue-create-copy"><h3>{copy.title}</h3><pre>{copy.body}</pre></article>;
}
