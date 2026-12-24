// 원문은 이 패널의 메모리 안에만 존재한다. 생성 의도의 재개는 Gateway의 공유본 기록으로 한다.
// 두 단계이다 (plan 55): 쓰고, 공유본을 보고 만든다. 만들기가 보내는 승인은 지금 화면에 보이는 공유본의 값이다.
import { useEffect, useRef, useState } from "react";
import { askConfirm } from "../design/askConfirm";
import { Icon } from "../design/icons";
import { useUnsavedEditsHold } from "../session/unsavedEdits";
import { IssueCreationOutcome, SharedCopyView } from "./IssueCreationOutcome";
import {
  creationStatus, ISSUE_CREATE_METHOD, sameCreationApproval,
  type IssueCreationApproval, type IssueCreationIntent, type IssueCreationOpened,
  type IssueCreationPreview, type IssueCreationPublished, type IssueCreationTarget,
} from "./issueCreation";
import {
  cancelledByUser, expectedLabels, issueReadinessDisplay, shiftSpans, validationErrorText, type IssueDraftSpan, type IssueDraftValidationError,
} from "./issueDraft";
import { IssueReadinessPanel } from "./IssueReadinessPanel";
import { addMissingSections, composeBody, splitBody, templateChanged } from "./issueSections";
import { IssueWriteStep, type IssueWriting } from "./IssueWriteStep";
import type { GatewayRequest } from "./notionHub";
import { newValidationId, ValidationCancel } from "./ValidationCancel";
import "./IssueDraftPanel.css";
import "./IssueCreationPanel.css";

const REFUSED: Record<string, string> = {
  approval_mismatch: "확인한 공유본과 지금 값이 다릅니다.",
  repository_changed: "저장소 식별자가 바뀌었습니다. 이 화면을 닫고 다시 여세요.",
  intent_not_current: "더 최근의 기록이 있습니다. 만든 기록을 다시 읽으세요.",
  intent_abandoned: "이미 끝낸 기록입니다. 이 화면을 닫고 다시 여세요.",
  intent_requires_confirmation: "이미 보냈을 수 있는 요청입니다. 만든 기록을 먼저 확인하세요.",
  frozen_approval_changed: "기록된 승인과 지금 정책이 다릅니다.",
  target: "승인한 저장소와 요청 대상이 다릅니다.",
  intent: "승인한 기록과 요청이 다릅니다.",
  shared_copy: "승인한 공유본과 요청 내용이 다릅니다.",
  policy_version: "이슈 정책이 바뀌었습니다.",
  template_version: "템플릿이 바뀌었습니다.",
};
const CHANGED_ELSEWHERE = "다른 곳에서 이 이슈의 기록이 바뀌었습니다. 쓰던 글을 복사한 뒤 이 화면을 닫고 다시 여세요.";
const DISCARD_QUESTION = "쓰던 이슈는 저장되지 않습니다. 닫을까요?";
const EMPTY: IssueWriting = { title: "", sections: [], spans: [] };
const errorMessage = (cause: unknown) => cause instanceof Error ? cause.message : String(cause);
const startWriting = ({ intent, title, body, template, requiredSections }: IssueCreationOpened): IssueWriting => intent.state === "prepared"
  ? { title, sections: splitBody([...template.requiredInputs.map((input) => input.label), ...requiredSections], body), spans: [] }
  : EMPTY;

export function IssueCreationPanel({ request, target, onClose, openExternal }: {
  request: GatewayRequest;
  target: IssueCreationTarget;
  onClose(): void;
  openExternal(url: string): void | Promise<void>;
}) {
  const [opened, setOpened] = useState<IssueCreationOpened | null>(null);
  const [writing, setWriting] = useState(EMPTY);
  const [labelInput, setLabelInput] = useState("");
  const [preview, setPreview] = useState<IssueCreationPreview | null>(null);
  /** 두 번째 단계에서 보고 있는 공유본과 그 승인 값이다. 새 미리보기의 값이 다르면 첫 단계로 돌아간다. */
  const [reviewing, setReviewing] = useState<{ copy: { title: string; body: string }; approval: IssueCreationApproval } | null>(null);
  const [blocked, setBlocked] = useState<IssueDraftValidationError[]>([]);
  const [tried, setTried] = useState(false);
  const [busy, setBusy] = useState(false);
  const [unknownRequest, setUnknownRequest] = useState(false);
  /** 결과를 모르는 동안 다른 곳에서 새 이슈를 쓰기 시작했다. */
  const [replaced, setReplaced] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [refresh, setRefresh] = useState(0);
  const [validationId, setValidationId] = useState<string | null>(null);
  const epoch = useRef(0);
  const busyRef = useRef(false);
  const reviewingRef = useRef(reviewing);
  reviewingRef.current = reviewing;
  const root = useRef<HTMLElement>(null);
  const reviewBody = useRef<HTMLDivElement>(null);

  const reset = () => {
    setPreview(null);
    setReviewing(null);
    setBlocked([]);
    setUnknownRequest(false);
    setReplaced(false);
  };
  const installOpened = (next: IssueCreationOpened) => {
    reset();
    setLabelInput("");
    setTried(false);
    setOpened(next);
    // Frozen intents expose only the approved shared copy, never a rewritten raw draft.
    setWriting(startWriting(next));
  };
  const installIntent = (intent: IssueCreationIntent) => {
    reset();
    setOpened((current) => current ? { ...current, intent } : current);
    if (intent.state !== "prepared") setWriting(EMPTY);
  };
  /** 보냈을 수 있는 요청이 실패했다. 승인을 버리고 기록을 다시 읽는 것만 허용한다. 원문은 기록을 읽은 뒤에 돌려주거나 버린다. */
  const loseRequest = () => {
    reset();
    setUnknownRequest(true);
  };

  useEffect(() => {
    const generation = ++epoch.current;
    reset();
    busyRef.current = false;
    setBusy(false);
    setWriting(EMPTY);
    setNotice(null);
    setOpened(null);
    setError(null);
    void request<IssueCreationOpened>(ISSUE_CREATE_METHOD.open, target).then(
      (next) => { if (epoch.current === generation) installOpened(next); },
      (cause: unknown) => { if (epoch.current === generation) setError(errorMessage(cause)); },
    );
    return () => { epoch.current += 1; };
  }, [request, target.cwd, target.owner, target.repository]);

  const intent = opened?.intent;
  const editable = intent?.state === "prepared" && !unknownRequest;
  const resumable = (intent?.state === "held" || intent?.state === "recorded") && !unknownRequest;
  const { title, sections, spans } = writing;
  const body = composeBody(sections);
  const text = () => editable ? { title, body, spans } : { title: intent?.sharedCopy?.title ?? "", body: intent?.sharedCopy?.body ?? "", spans: [] };
  const dirty = intent?.state === "prepared" && (title !== opened!.title || spans.length > 0 || body !== composeBody(startWriting(opened!).sections));

  useUnsavedEditsHold(dirty ? DISCARD_QUESTION : null);

  useEffect(() => {
    setPreview(null);
    if (!intent || busy || (!editable && !resumable)) return;
    let current = true;
    const timer = window.setTimeout(() => {
      void request<IssueCreationPreview>(ISSUE_CREATE_METHOD.preview, {
        target, intentId: intent.intentId, expectedLabels: expectedLabels(labelInput), text: text(),
      }).then(
        (next) => {
          if (!current) return;
          setPreview(next);
          setError(null);
          const shown = reviewingRef.current;
          if (shown && (!next.approval || !sameCreationApproval(shown.approval, next.approval))) {
            setReviewing(null);
            setNotice("공유본이나 정책이 바뀌었습니다. 공유본을 다시 확인하세요.");
          }
        },
        (cause: unknown) => { if (current) setError(errorMessage(cause)); },
      );
    }, 300);
    return () => { current = false; window.clearTimeout(timer); };
  }, [request, target.cwd, target.owner, target.repository, intent?.intentId, intent?.state, title, body, spans, labelInput, refresh, busy, unknownRequest]);

  useEffect(() => { if (reviewing) reviewBody.current?.focus(); }, [reviewing !== null]);

  const perform = async <T,>(method: string, params: unknown, accept: (result: T) => void, uncertainOnFailure = false) => {
    if (busyRef.current) return;
    busyRef.current = true;
    setBusy(true);
    setError(null);
    setNotice(null);
    const generation = epoch.current;
    try {
      const result = await request<T>(method, params);
      if (generation === epoch.current) accept(result);
    } catch (cause) {
      if (generation !== epoch.current) return;
      setError(errorMessage(cause));
      if (uncertainOnFailure) loseRequest();
    } finally {
      if (generation === epoch.current) {
        busyRef.current = false;
        setBusy(false);
      }
    }
  };

  /** 글이 바뀌면 앞의 검사와 안내는 지금 글의 것이 아니다. */
  const write = (next: IssueWriting) => {
    if (!editable || busyRef.current) return;
    setPreview(null);
    setBlocked([]);
    setNotice(null);
    setError(null);
    setWriting(next);
  };
  const editTitle = (value: string) => write({ ...writing, title: value, spans: shiftSpans(spans, "title", title, value) });
  const editSection = (index: number, value: string) => {
    const next = sections.map((section, at) => at === index ? { ...section, value } : section);
    write({ ...writing, sections: next, spans: shiftSpans(spans, "body", body, composeBody(next)) });
  };
  const changeSpans = (next: IssueDraftSpan[]) => write({ ...writing, spans: next });

  const publish = (approval: IssueCreationApproval, sharedCopyOnly: boolean) => {
    if (!intent) return;
    const id = newValidationId();
    setValidationId(id);
    setBlocked([]);
    void perform<IssueCreationPublished>(ISSUE_CREATE_METHOD.publish, {
      target, intentId: intent.intentId, text: text(), approval, sharedCopyOnly, validationId: id,
    }, (published) => {
      if (published.status === "blocked") {
        const errors = published.preview.preview.status === "ready" ? published.preview.preview.errors : [];
        setBlocked(errors);
        setNotice(cancelledByUser(errors) ? "검증을 취소해서 만들지 않았습니다." : "검증을 통과하지 못해 만들지 않았습니다.");
      } else if (published.status === "refused") {
        setRefresh((value) => value + 1);
        const recoverIntent = published.reason === "intent_not_current" || published.reason === "intent_requires_confirmation";
        // 거절은 이 글을 보내지 않았다는 답이다. 쓰던 글은 복사할 수 있게 남긴다.
        if (recoverIntent && !editable) loseRequest(); else setReviewing(null);
        setNotice("만들지 않았습니다. " + (recoverIntent && editable ? CHANGED_ELSEWHERE
          : (REFUSED[published.reason] ?? "요청이 지금 기록과 다릅니다.") + (recoverIntent ? "" : " 공유본을 다시 확인하세요.")));
      } else {
        installIntent(published.intent);
      }
    }, true).finally(() => setValidationId(null));
  };

  const recheck = () => intent && perform<IssueCreationIntent>(ISSUE_CREATE_METHOD.recheck, { target, intentId: intent.intentId }, installIntent);
  const confirm = (url: string) => intent && perform<IssueCreationIntent>(ISSUE_CREATE_METHOD.confirm, { target, intentId: intent.intentId, url }, installIntent);
  const restart = (acknowledgeUncertain: boolean) => intent && perform<IssueCreationOpened>(ISSUE_CREATE_METHOD.restart, {
    target, previousIntentId: intent.intentId, acknowledgeUncertain,
  }, installOpened, true);
  const keepWriting = (next: IssueCreationOpened) => setWriting({ ...writing, sections: addMissingSections(sections, startWriting(next).sections) });
  const reopen = () => perform<IssueCreationOpened>(ISSUE_CREATE_METHOD.open, target, (next) => {
    // 다른 기록은 앞의 요청에 대해 아무것도 알려 주지 않는다. 새 기록에 쓰던 글을 넣으면 같은 이슈를 두 번 만들 수 있다.
    if (intent?.state === "prepared" && next.intent.intentId !== intent.intentId) {
      setReplaced(true);
      return;
    }
    installOpened(next);
    // 아직 준비 상태인 같은 기록은 보내지 않았다는 증거이다. 쓰던 글을 돌려준다.
    if (next.intent.state === "prepared" && sections.length > 0) keepWriting(next);
  });
  /** 쓰던 글을 두고 템플릿만 다시 읽는다. 준비 중인 기록을 여는 것은 새 기록을 만들지 않는다. */
  const refreshTemplate = () => perform<IssueCreationOpened>(ISSUE_CREATE_METHOD.open, target, (next) => {
    if (next.intent.intentId !== intent?.intentId || next.intent.state !== "prepared") {
      setError(CHANGED_ELSEWHERE);
      return;
    }
    setOpened(next);
    keepWriting(next);
  });
  const close = async () => { if (!dirty || await askConfirm(DISCARD_QUESTION, "닫기")) onClose(); };

  const name = target.owner + "/" + target.repository;
  const draft = preview?.preview ?? null;
  const ready = draft?.status === "ready" ? draft : null;
  const strict = tried || dirty;
  const stale = Boolean(opened && ready && templateChanged(sections, opened.template.requiredInputs, ready.errors));
  const canReview = Boolean(ready?.publishable && preview?.approval);
  const next = () => {
    if (ready && preview?.approval && canReview) { setReviewing({ copy: ready.sharedCopy, approval: preview.approval }); setNotice(null); return; }
    // 고칠 것이 있으면 넘어가지 않고 첫 자리로 간다.
    setTried(true);
    root.current?.querySelector<HTMLElement>(".issue-create-field:has(b, i) :is(input, textarea, select), .issue-create-asks")?.focus();
  };
  const status = stale ? { text: "쓰는 동안 템플릿이 바뀌었습니다. 다시 읽어도 쓰던 글은 남습니다.", warn: true } : writingStatus(draft, strict, canReview);
  const approvedNow = Boolean(reviewing && preview?.approval && sameCreationApproval(reviewing.approval, preview.approval));
  const blockedReasons = blocked.length > 0 && <ul className="issue-create-warn" data-testid="issue-draft-errors">
    {blocked.map((each, index) => <li key={index}>{validationErrorText(each)}</li>)}
  </ul>;
  const messages = <>
    {error && <span className="error" role="alert" data-testid="issue-create-error">{error}</span>}
    {notice && <span className="issue-create-warn" role="status" data-testid="issue-create-notice">{notice}</span>}
  </>;

  return (
    <aside className="issue-create" data-testid="issue-create-panel" ref={root}>
      <header className="issue-create-head">
        <h2>새 이슈 <span className="muted">{name}</span></h2>
        {editable && <ol className="issue-create-steps">
          <li aria-current={reviewing ? undefined : "step"}>1 쓰기</li><li aria-current={reviewing ? "step" : undefined}>2 확인하고 만들기</li>
        </ol>}
        <button type="button" className="icon-button" aria-label="새 이슈 닫기" onClick={() => void close()} data-testid="issue-create-close"><Icon name="close" size={15} /></button>
      </header>
      {!opened || !intent ? <div className="issue-create-body">
        {error ? <><p className="error" data-testid="issue-create-error">{error}</p><button type="button" className="button" onClick={() => void reopen()} disabled={busy}>다시 시도</button></>
          : <p className="muted">템플릿을 읽는 중…</p>}
      </div>
        : !editable ? <div className="issue-create-body"><div className="issue-create-outcome" data-testid="issue-create-status" data-status={unknownRequest ? "needs_confirmation" : creationStatus(intent)}>
          <IssueCreationOutcome key={intent.intentId} intent={intent} name={name} unknownRequest={unknownRequest} busy={busy}
            sharedOnly={!preview ? "checking" : preview.approval ? "allowed" : "policy_changed"}
            onReopen={() => void reopen()} onRecheck={() => void recheck()} onConfirm={(url) => void confirm(url)} onRestart={(known) => void restart(known)}
            onSharedOnly={() => { if (preview?.approval) publish(preview.approval, true); }} onOpenUrl={(url) => void openExternal(url)} />
          {replaced && <label className="issue-create-warn">다른 곳에서 새 이슈를 쓰기 시작했습니다. GitHub 에서 앞의 이슈가 만들어졌는지 확인하세요. 이 글이 더 필요하면 복사한 뒤 이 화면을 닫으세요.
            <textarea readOnly rows={8} value={title + "\n\n" + body} data-testid="issue-create-kept" />
          </label>}
          <ValidationCancel validationId={validationId} request={request} testId="issue-create-cancel-validation" />
          {messages}
          {blockedReasons}
          {error && resumable && !preview && <button type="button" className="button" onClick={() => setRefresh((value) => value + 1)}>다시 검사</button>}
        </div></div>
          : <>
            <div className="issue-create-body" ref={reviewBody} tabIndex={reviewing ? -1 : undefined} data-testid={reviewing ? "issue-create-review" : "issue-create-write"}>
              {reviewing ? <>
                <p className="muted">이 내용이 {name} 에 그대로 올라갑니다.</p>
                <SharedCopyView copy={reviewing.copy} />
                {blockedReasons}
                <details className="issue-create-auto" data-testid="issue-create-auto">
                  <summary><Icon name="bolt" size={13} />만든 뒤 자동화: {automationLine(preview)}</summary>
                  <IssueReadinessPanel result={draft?.readiness} pending={preview === null && error === null} labels={labelInput} disabled={busy}
                    onLabelsChange={(value) => { setPreview(null); setLabelInput(value); }}
                    onRefresh={() => { setPreview(null); setRefresh((value) => value + 1); }} />
                </details>
              </> : <IssueWriteStep opened={opened} writing={writing} body={body} preview={draft} strict={strict} disabled={busy}
                onTitle={editTitle} onSection={editSection} onSpans={changeSpans} onNotice={setNotice} />}
            </div>
            <footer className="issue-create-bar" data-testid="issue-create-status" data-status={creationStatus(intent)}>
              <div>{error || notice ? messages
                : <span role="status" className={status.warn ? "issue-create-warn" : "muted"}>{status.text}</span>}</div>
              {error && !preview && <button type="button" className="button" disabled={busy} onClick={() => setRefresh((value) => value + 1)} data-testid="issue-create-retry">다시 검사</button>}
              {reviewing ? <>
                <ValidationCancel validationId={validationId} request={request} testId="issue-create-cancel-validation" />
                <button type="button" className="button" disabled={busy} onClick={() => { setReviewing(null); setBlocked([]); setNotice(null); }} data-testid="issue-create-back">고치기</button>
                <button type="button" className="button primary" disabled={busy || !approvedNow} onClick={() => publish(reviewing.approval, false)} data-testid="issue-create-publish">{busy ? "만드는 중…" : "이 내용으로 이슈 만들기"}</button>
              </> : stale
                ? <button type="button" className="button primary" disabled={busy} onClick={() => void refreshTemplate()} data-testid="issue-create-refresh-template">템플릿 새로 고침</button>
                : <button type="button" className="button primary" disabled={busy || !preview} onClick={next} data-testid="issue-create-next">다음: 공유본 확인</button>}
            </footer>
          </>}
    </aside>
  );
}

function writingStatus(draft: IssueCreationPreview["preview"] | null, strict: boolean, canReview: boolean): { text: string; warn: boolean } {
  if (!draft) return { text: "검사하는 중…", warn: false };
  if (draft.status === "needs_confirmation") return { text: `가린 글 ${draft.spanIndexes.length}개의 처리를 고르세요.`, warn: true };
  if (draft.status === "invalid_span") return { text: `가린 글 ${draft.spanIndex + 1}의 범위가 맞지 않습니다. 지우고 다시 가리세요.`, warn: true };
  if (draft.validatorAbsent) return { text: "검증기가 없어서 만들 수 없습니다. 템플릿을 고치세요.", warn: true };
  const count = draft.errors.length;
  if (count > 0) return strict ? { text: `고칠 것 ${count}개`, warn: true } : { text: `필수 ${count}칸을 채우세요.`, warn: false };
  return canReview ? { text: "만들 수 있습니다. 아직 보내지 않았습니다.", warn: false } : { text: "지금은 만들 수 없습니다. 이 화면을 닫고 다시 여세요.", warn: true };
}

function automationLine(preview: IssueCreationPreview | null): string {
  const display = issueReadinessDisplay(preview?.preview.readiness, preview === null);
  if (display.status === "pending") return "검사하는 중…";
  if (display.status === "unavailable") return "결과 없음";
  return display.status === "assessed" ? display.assessment.modeSummary : display.summary;
}
