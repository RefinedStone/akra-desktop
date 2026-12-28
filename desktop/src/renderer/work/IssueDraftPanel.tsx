// 이슈 고치기이다 (#2426). 새 이슈와 같은 두 단계이다 (plan 55): 쓰고, 공유본을 보고 게시한다. 게시가 보내는 승인은 지금 화면에 보이는
// 공유본의 값이다. 검증, 마스킹, 승인 검사, 게시 의도 기록은 Gateway 가 한다.
//
// 이 패널의 입력은 민감 입력 경로이다. 로컬 글은 이 컴포넌트의 상태에만 있다. 대화 입력창의 초안, 자동 저장,
// localStorage, 콘솔에 쓰지 않는다. 패널을 닫으면 사라진다. 고친 글이 있으면 닫기 전에 묻는다.
import { useEffect, useMemo, useRef, useState } from "react";

import { t } from "../../shared/i18n";
import { T } from "../design/T";
import "./IssueDraftPanel.css";
import "./IssueCreationPanel.css";
import { askConfirm } from "../design/askConfirm";
import { Icon } from "../design/icons";
import { useUnsavedEditsHold } from "../session/unsavedEdits";
import type { DelegationActions } from "./DelegationPanel";
import { SharedCopyView } from "./IssueCreationOutcome";
import { IssueDraftOutcome, type IssueDraftOutcomeStatus } from "./IssueDraftOutcome";
import { IssueDraftReview } from "./IssueDraftReview";
import { IssueAutomationForecast } from "./IssueReadinessPanel";
import { composeBody, oneField, splitExisting, templateChanged } from "./issueSections";
import { IssueWriteStep, writingStatus, type IssueWriting } from "./IssueWriteStep";
import {
  cancelledByUser, intentStatus, expectedLabels, ISSUE_METHOD, publishStatus, sameApproval, shiftSpans, validationErrorText,
  type IssueDraftApproval, type IssueDraftField, type IssueDraftIntent, type IssueDraftOpened, type IssueDraftPreview,
  type IssueDraftPublished, type IssueDraftSpan, type IssueDraftTarget, type IssueDraftValidationError, type IssuePublishStatus,
} from "./issueDraft";
import type { GatewayRequest } from "./notionHub";
import { newValidationId, ValidationCancel } from "./ValidationCancel";

/** 입력이 멈춘 뒤 미리보기를 다시 만들 때까지의 시간이다. */
const PREVIEW_DELAY_MS = 300;
const DISCARD_QUESTION = t("work.askDiscardEdit");
const SENT_QUESTION = t("work.askDiscardSent");
const REFUSED: Record<string, string> = {
  target: t("work.wrongIssue"),
  shared_copy: t("work.approvalMismatch"),
  policy_version: t("work.policyChanged"),
  template_version: t("work.templateChanged"),
};
const EMPTY: IssueWriting = { title: "", sections: [], spans: [] };
const errorMessage = (cause: unknown) => cause instanceof Error ? cause.message : String(cause);
/** 입력창은 줄바꿈을 한 글자로 센다. 원격의 글에 `\r\n` 이 있으면 가리는 자리가 어긋나므로 먼저 맞춘다. */
const oneLineBreak = (text: string) => text.replace(/\r\n?/g, "\n");
const startWriting = ({ title, body, template, requiredSections }: IssueDraftOpened): IssueWriting => ({
  title, sections: splitExisting(template.requiredInputs, requiredSections, body), spans: [],
});

export function IssueDraftPanel({ request, reviewJobs, target, onClose }: { readonly target: IssueDraftTarget; readonly request: GatewayRequest; readonly reviewJobs: Pick<DelegationActions, "detail" | "cancel">; onClose(): void }) {
  const [opened, setOpened] = useState<IssueDraftOpened | null>(null);
  const [writing, setWriting] = useState(EMPTY);
  const [labelInput, setLabelInput] = useState("");
  const [preview, setPreview] = useState<IssueDraftPreview | null>(null);
  /** 두 번째 단계에서 보고 있는 공유본과 그 승인 값이다. 새 미리보기의 값이 다르면 첫 단계로 돌아간다. */
  const [reviewing, setReviewing] = useState<{ copy: { title: string; body: string }; approval: IssueDraftApproval } | null>(null);
  const [outcome, setOutcome] = useState<IssueDraftOutcomeStatus | null>(null);
  // 외부 변경 뒤에 다시 읽은 원격 글이다. 사용자가 자기 글과 견준다.
  const [remoteText, setRemoteText] = useState<{ title: string; body: string } | null>(null);
  const [blocked, setBlocked] = useState<IssueDraftValidationError[]>([]);
  const [notice, setNotice] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  // 정책 파일은 이 화면 밖에서 바뀐다. 이 값을 올리면 미리보기를 다시 만든다.
  const [refresh, setRefresh] = useState(0);
  const [validationId, setValidationId] = useState<string | null>(null);
  const epoch = useRef(0);
  const busyRef = useRef(false);
  const reviewingRef = useRef(reviewing);
  reviewingRef.current = reviewing;
  const root = useRef<HTMLElement>(null);
  const scroll = useRef<HTMLDivElement>(null);

  const perform = async <T,>(send: () => Promise<T>, accept: (result: T) => void) => {
    if (busyRef.current) return;
    busyRef.current = true;
    setBusy(true);
    setError(null);
    setNotice(null);
    const generation = epoch.current;
    try {
      const result = await send();
      if (generation === epoch.current) accept(result);
    } catch (cause) {
      if (generation === epoch.current) setError(errorMessage(cause));
    } finally {
      if (generation === epoch.current) {
        busyRef.current = false;
        setBusy(false);
      }
    }
  };

  /** 원격을 읽는다. `keepDraft` 이면 사용자의 글을 두고 편집 기준만 바꾼다 (외부 변경 뒤). */
  const open = (keepDraft: boolean) => perform(() => request<IssueDraftOpened>(ISSUE_METHOD.open, target), (answer) => {
    const next = { ...answer, title: oneLineBreak(answer.title), body: oneLineBreak(answer.body) };
    // 끝난 게시는 새 편집을 막지 않는다. 결과를 모르는 게시만 먼저 답을 정한다.
    const last = intentStatus(next.intent);
    setOpened(next);
    setPreview(null);
    setReviewing(null);
    setBlocked([]);
    setOutcome(!keepDraft && last?.kind === "needs_confirmation" ? last : null);
    setRemoteText(keepDraft ? { title: next.title, body: next.body } : null);
    if (!keepDraft) {
      setWriting(startWriting(next));
      setLabelInput("");
    }
  });

  useEffect(() => {
    epoch.current += 1;
    busyRef.current = false;
    setOpened(null);
    void open(false);
    return () => { epoch.current += 1; };
    // 대상이 바뀌면 처음부터 다시 읽는다.
  }, [request, target]);

  const { title, sections, spans } = writing;
  const start = useMemo(() => opened && startWriting(opened), [opened]);
  const composed = composeBody(sections);
  const sameBody = start !== null && composed === composeBody(start.sections);
  // 합친 글은 끝에 줄바꿈을 더한다. 본문을 고치지 않았으면 원격의 글을 그대로 보낸다.
  const body = opened && sameBody ? opened.body : composed;
  const text = { title, body, spans };
  const dirty = start !== null && outcome?.kind !== "confirmed" && (title !== start.title || !sameBody || spans.length > 0);
  const question = !dirty ? null : validationId !== null || outcome?.kind === "needs_confirmation" || outcome?.kind === "unread" ? SENT_QUESTION : DISCARD_QUESTION;
  useUnsavedEditsHold(question);

  useEffect(() => {
    setPreview(null);
    if (!opened || outcome || busy) return;
    let current = true;
    const timer = window.setTimeout(() => {
      request<IssueDraftPreview>(ISSUE_METHOD.preview, { target, text, expectedLabels: expectedLabels(labelInput) }).then(
        (next) => {
          if (!current) return;
          setPreview(next);
          const shown = reviewingRef.current;
          // 승인은 그때의 공유본, 정책 판, 템플릿 판에 묶여 있다. 하나라도 바뀌면 다시 확인한다.
          if (shown && !(next.status === "ready" && sameApproval(shown.approval, next.approval))) {
            setReviewing(null);
            setNotice(t("work.copyOrPolicyChanged"));
          }
        },
        (cause: unknown) => { if (current) setError(errorMessage(cause)); },
      );
    }, PREVIEW_DELAY_MS);
    return () => { current = false; window.clearTimeout(timer); };
  }, [request, target, opened, outcome, busy, title, body, spans, labelInput, refresh]);

  useEffect(() => { if (reviewing) scroll.current?.focus(); }, [reviewing !== null]);

  /** 글이 바뀌면 앞의 검사와 안내는 지금 글의 것이 아니다. */
  const write = (next: IssueWriting) => {
    if (busyRef.current) return;
    setPreview(null);
    setBlocked([]);
    setNotice(null);
    setError(null);
    setWriting(next);
  };
  const editTitle = (value: string) => write({ ...writing, title: value, spans: shiftSpans(spans, "title", title, value) });
  const editSection = (index: number, value: string) => {
    const next = sections.map((section, at) => at === index ? { ...section, value } : section);
    write({ ...writing, sections: next, spans: shiftSpans(spans, "body", composed, composeBody(next)) });
  };
  /** 검토의 권고를 넣는다. 권고는 본문 전체를 바꾸므로 칸의 경계를 믿지 않고 한 칸으로 고친다. */
  const applyAdvice = (field: IssueDraftField, value: string, reviewed: IssueDraftSpan[]) => {
    write(field === "title" ? { ...writing, title: value, spans: reviewed } : { ...writing, sections: oneField(value), spans: reviewed });
    setReviewing(null);
    setNotice(t("work.adviceApplied"));
  };

  const settle = (next: IssuePublishStatus | IssueDraftOutcomeStatus | null) => {
    if (next?.kind === "refused") {
      setOutcome(null);
      setReviewing(null);
      setRefresh((value) => value + 1);
      setNotice(t("work.notPublished", { reason: REFUSED[next.reason] ?? t("work.valuesDiffer") }));
      return;
    }
    // 게시한 뒤에는 로컬 글을 버린다. 이어서 고치면 원격의 글에서 다시 시작한다.
    if (next?.kind === "confirmed") { setWriting(EMPTY); setReviewing(null); }
    setOutcome(next);
  };

  /** 답을 잃은 게시를 기록에서 찾는다. 읽기만 한다. 이 화면을 열 때 이미 있던 의도는 이번 게시가 아니다. 없으면 보내지 않은 것이다. */
  const findSent = async (): Promise<ReturnType<typeof intentStatus> | { kind: "unread" }> => {
    const now = await request<IssueDraftOpened>(ISSUE_METHOD.open, target).catch(() => null);
    if (!now) return { kind: "unread" };
    return now.intent?.intentId === opened?.intent?.intentId ? null : intentStatus(now.intent);
  };

  const publish = (approval: IssueDraftApproval, sharedCopyOnly: boolean) => {
    if (!opened) return;
    const id = newValidationId();
    setValidationId(id);
    setBlocked([]);
    void perform(async () => {
      try {
        return { published: await request<IssueDraftPublished>(ISSUE_METHOD.publish, {
          target, text, approval, editBasis: opened.editBasis, sharedCopyOnly, validationId: id,
        }) };
      } catch (cause) {
        const sent = await findSent();
        if (!sent) throw cause;
        return { sent };
      }
    }, (answer) => {
      if (answer.sent) { settle(answer.sent); return; }
      const { published } = answer;
      if (published.status !== "blocked") { settle(publishStatus(published)); return; }
      const errors = published.preview.status === "ready" ? published.preview.errors : [];
      setOutcome(null);
      setBlocked(errors);
      setNotice(cancelledByUser(errors) ? t("work.notPublishedCancelled") : t("work.notPublishedFailed"));
    }).finally(() => setValidationId(null));
  };

  const recheck = () => perform(() => request<{ intent: IssueDraftIntent | null }>(ISSUE_METHOD.recheck, target), ({ intent }) => {
    const next = intentStatus(intent);
    settle(next);
    if (next?.kind === "needs_confirmation") setNotice(t("work.stillUnknown"));
    if (!next) { setReviewing(null); setNotice(t("work.nothingToCheck")); }
  });
  const readAgain = () => perform(findSent, (sent) => {
    settle(sent);
    if (sent?.kind === "unread") setNotice(t("work.notReadYet"));
    if (!sent) { setReviewing(null); setNotice(t("work.noPublishRecord")); }
  });
  const abandon = (intentId: string) => perform(() => request(ISSUE_METHOD.abandon, { cwd: target.cwd, intentId }), () => {
    setOutcome(null);
    setReviewing(null);
    setNotice(t("work.checkStopped"));
  });

  const close = async () => { if (question === null || await askConfirm(question, t("common.close"))) onClose(); };

  const name = "jira" in target ? target.displayKey : `${target.owner}/${target.repository}#${target.number}`;
  const ready = preview?.status === "ready" ? preview : null;
  const stale = Boolean(opened && ready && templateChanged(sections, opened.template.requiredInputs, ready.errors));
  const next = () => {
    if (ready?.publishable) { setReviewing({ copy: ready.sharedCopy, approval: ready.approval }); setNotice(null); return; }
    // 고칠 것이 있으면 넘어가지 않고 첫 자리로 간다.
    root.current?.querySelector<HTMLElement>(preview?.status === "needs_confirmation" ? ".issue-create-asks"
      : ".issue-create-field:has(b) :is(input, textarea, select), [data-testid='issue-draft-body']")?.focus();
  };
  /** 글은 그대로이고 정책이나 예상 라벨만 다시 본다. */
  const checkAgain = () => { setPreview(null); setError(null); setRefresh((value) => value + 1); };
  const status = stale ? { text: t("work.sectionsDiffer"), warn: true }
    : ready?.publishable && !dirty ? { text: t("work.nothingEdited"), warn: false } : writingStatus(preview, true, Boolean(ready?.publishable), "publish");
  const approvedNow = Boolean(reviewing && ready && sameApproval(reviewing.approval, ready.approval));
  const messages = <>
    {error && <span className="error" role="alert" data-testid="issue-draft-action-error">{error}</span>}
    {notice && <span className="issue-create-warn" role="status" data-testid="issue-draft-notice">{notice}</span>}
  </>;

  return (
    <aside className="issue-create" data-testid="issue-draft-panel" ref={root}>
      <header className="issue-create-head">
        <h2><T k="work.editIssueTitle" values={{ repository: <span className="muted">{name}</span> }} /></h2>
        {opened && !outcome && <ol className="issue-create-steps">
          <li aria-current={reviewing ? undefined : "step"}>{t("work.stepWrite")}</li><li aria-current={reviewing ? "step" : undefined}>{t("work.stepPublish")}</li>
        </ol>}
        <button type="button" className="icon-button" aria-label={t("work.closeEditIssue")} onClick={() => void close()} data-testid="issue-draft-close"><Icon name="close" size={15} /></button>
      </header>
      {!opened ? <div className="issue-create-body">
        {error ? <><p className="error" data-testid="issue-draft-error">{t("work.issueUnreadable", { reason: error })}</p>
          <button type="button" className="button" disabled={busy} onClick={() => void open(false)}>{t("common.retry")}</button></>
          : <p className="muted">{t("work.readingIssue")}</p>}
      </div>
        : outcome ? <div className="issue-create-body"><div className="issue-create-outcome" data-testid="issue-draft-status" data-status={outcome.kind}>
          <IssueDraftOutcome status={outcome} name={name} busy={busy} onClose={onClose} onContinue={() => void open(false)}
            onRecheck={() => void recheck()} onReadAgain={() => void readAgain()} onAbandon={(id) => void abandon(id)} onReload={() => void open(true)} onDiscard={() => void open(false)}
            onSharedOnly={() => { if (reviewing) publish(reviewing.approval, true); }} onBack={() => { setOutcome(null); setReviewing(null); }} />
          <ValidationCancel validationId={validationId} request={request} testId="issue-draft-cancel-validation" />
          {messages}
        </div></div>
          : <>
            <div className="issue-create-body" ref={scroll} tabIndex={reviewing ? -1 : undefined} data-testid={reviewing ? "issue-draft-review" : "issue-draft-write"}>
              {reviewing ? <>
                <p className="muted">{t("work.becomesIssue", { repository: name })}</p>
                <SharedCopyView copy={reviewing.copy} />
                {blocked.length > 0 && <ul className="issue-create-warn" data-testid="issue-draft-errors">
                  {blocked.map((each, index) => <li key={index}>{validationErrorText(each)}</li>)}
                </ul>}
                <IssueAutomationForecast label={t("work.automationAfterPublish")} result={preview?.readiness} pending={preview === null && error === null} labels={labelInput} disabled={busy}
                  onLabelsChange={(value) => { setLabelInput(value); checkAgain(); }} onRefresh={checkAgain} />
              </> : <>
                {remoteText && <details open className="issue-create-auto" data-testid="issue-draft-remote">
                  <summary>{t("work.currentText")}</summary>
                  <SharedCopyView copy={remoteText} />
                </details>}
                <IssueWriteStep opened={opened} writing={writing} body={body} preview={preview} strict disabled={busy}
                  onTitle={editTitle} onSection={editSection} onSpans={(value) => write({ ...writing, spans: value })} onNotice={setNotice} />
              </>}
              {/* 쓰기로 돌아가도 맡긴 검토를 잃지 않게 숨겨만 둔다. */}
              <div hidden={!reviewing}><IssueDraftReview request={request} jobs={reviewJobs} target={target} preview={ready} text={text} disabled={busy} onEdit={applyAdvice} /></div>
            </div>
            <footer className="issue-create-bar">
              <div>{error || notice ? messages
                : <span role="status" className={status.warn ? "issue-create-warn" : "muted"}>{status.text}</span>}</div>
              {error && !preview && <button type="button" className="button" disabled={busy} onClick={checkAgain}>{t("work.checkAgain")}</button>}
              {reviewing ? <>
                <ValidationCancel validationId={validationId} request={request} testId="issue-draft-cancel-validation" />
                <button type="button" className="button" disabled={busy} onClick={() => { setReviewing(null); setBlocked([]); setNotice(null); }} data-testid="issue-draft-back">{t("work.revise")}</button>
                <button type="button" className="button primary" disabled={busy || !approvedNow || !dirty} onClick={() => publish(reviewing.approval, false)} data-testid="issue-draft-publish">{busy ? t("work.publishing") : t("work.publishWithThis")}</button>
              </> : stale
                ? <button type="button" className="button primary" disabled={busy} onClick={() => setWriting({ ...writing, sections: oneField(body) })} data-testid="issue-draft-one-field">{t("work.oneField")}</button>
                : <button type="button" className="button primary" disabled={busy || !preview} onClick={next} data-testid="issue-draft-next">{t("work.nextCopy")}</button>}
            </footer>
          </>}
    </aside>
  );
}
