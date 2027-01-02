import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { kernelTextOf, t } from "../../shared/i18n";
import { issueReasonText } from "./kernelText";
import { isVaultRestoreTarget } from "../../shared/vaultRestore";
import { Markdown } from "../conversation/Markdown";
import { Icon } from "../design/icons";
import { T } from "../design/T";
import { formDraft, setFormDraft, useFormDraft } from "../session/uiStore";
import { IssueTriageView } from "./IssueTriageView";
import { IssueDecisionCards, IssueDecisionHistory } from "./IssueDecisionCards";
import { IssueInterventions } from "./IssueInterventions";
import { IssueExecutionTracking } from "./IssueExecutionTracking";
import {
  decisionDraftIdentity, interventionDraftIdentity, issueDraftIdentity,
  type IssueCommandOutcome, type IssueDecisionDraft, type IssueInterventionName, type ReadyIssueDetail,
} from "./issueInteractions";
import type { IssueDetailAnswer, IssueEventReference } from "./protocol";

interface IssueDetailProps {
  selectedIssue: IssueEventReference;
  detail: IssueDetailAnswer | null;
  loading: boolean;
  stale: boolean;
  error: string | null;
  busy: boolean;
  onAnswer(decisionId: string, option: string, note: string, criteria?: import("./protocol").TaskAcceptanceCriterion[]): Promise<void>;
  onIntervene(action: IssueInterventionName, message?: string, confirm?: boolean): Promise<IssueCommandOutcome>;
  onConfirmCommentRequest?: ((commentId: string) => Promise<IssueCommandOutcome>) | undefined;
  onOpenConversation(): Promise<void>;
  onRefresh(): Promise<void>;
  onBack(): void;
  onOpenUrl(url: string): void;
  /** 패널의 알림이다. 머리글 바로 아래에 두어 내용을 내려도 보인다. */
  children?: ReactNode;
}

type DetailTab = "progress" | "content" | "triage";
const DETAIL_TABS: readonly { id: DetailTab; label: string }[] = [
  { id: "progress", label: t("kernel.tabProgress") }, { id: "content", label: t("kernel.tabContent") }, { id: "triage", label: t("kernel.triage") },
];

type CommentRequest = NonNullable<ReadyIssueDetail["comment_requests"]>[number];

function sameIssue(left: IssueEventReference, right: IssueEventReference): boolean {
  return left.provider === right.provider
    && left.server_id === right.server_id
    && left.repository_id === right.repository_id
    && left.issue_id === right.issue_id
    && left.project_scope.workspace_dir === right.project_scope.workspace_dir;
}

export function IssueDetail(props: IssueDetailProps) {
  return <SelectedIssueDetail key={issueDraftIdentity(props.selectedIssue)} {...props} />;
}

/** 이 이슈에 쓰던 글이다. 결정의 키와 지시의 `basis` 가 지금 기준과 같을 때만 보인다. */
interface IssueDrafts {
  readonly decisions: readonly (readonly [string, IssueDecisionDraft])[];
  readonly steer: { readonly basis: string; readonly message: string } | null;
}
const NO_DRAFTS: IssueDrafts = { decisions: [], steer: null };

/** 현재 선택과 일치하는 최신 응답에서만 공유본을 읽는다. 저장된 판정의 stale 여부는 본문과 별개다. */
function SelectedIssueDetail({ selectedIssue, detail, loading, stale, error, busy, onAnswer, onIntervene, onConfirmCommentRequest, onOpenConversation, onRefresh, onBack, onOpenUrl, children }: IssueDetailProps) {
  const current = !stale && detail?.status === "ready" && sameIssue(selectedIssue, detail.item.issue) ? detail : null;
  // 재조회 중에도 쓰던 입력 칸은 남겨 포커스와 한글 조합을 지킨다. 서버의 과거 표시값은 각 카드가 숨긴다.
  const [lastReady, setLastReady] = useState<ReadyIssueDetail | null>(null);
  if (!stale && lastReady !== current) setLastReady(current);
  const form = stale ? lastReady : current;
  // 재조회 중에는 서버의 과거 표시값을 숨기되 사용자 초안은 보관한다. 패널을 닫아도 남는다.
  const draftKey = `issue:${issueDraftIdentity(selectedIssue)}`;
  const drafts = useFormDraft<IssueDrafts>(draftKey) ?? NO_DRAFTS;
  const saveDrafts = (next: IssueDrafts) => setFormDraft(draftKey, next.decisions.length > 0 || next.steer ? next : null);
  const basis = form ? interventionDraftIdentity(form) : "";
  const message = drafts.steer?.basis === basis ? drafts.steer.message : "";
  // 패널을 다시 열었을 때 쓰던 지시가 있으면 그 칸을 펴 둔다.
  const [controls, setControls] = useState({ basis: "", steering: false, cancelling: false });
  const { steering, cancelling } = controls.basis === basis ? controls : { steering: message !== "", cancelling: false };
  const missing = !stale && detail?.status === "not_found";
  useEffect(() => {
    if (!current && !missing) return;
    // 사라진 결정과 바뀐 기준의 초안은 폐기한다.
    const open = new Set((current?.open_decisions ?? []).map(decisionDraftIdentity));
    const decisions = drafts.decisions.filter(([key]) => open.has(key));
    const steer = current && drafts.steer?.basis === basis ? drafts.steer : null;
    if (decisions.length !== drafts.decisions.length || steer !== drafts.steer) saveDrafts({ decisions, steer });
    setControls((previous) => previous.basis === basis ? previous : { basis, steering, cancelling });
  }, [current, missing, basis, drafts]);
  const [openingOriginal, setOpeningOriginal] = useState(false);
  const [originalError, setOriginalError] = useState<string | null>(null);
  const item = current?.item ?? null;
  const shared = item?.current.status === "observed" && item.current.content.kind === "shared" ? item.current.content.shared_copy : null;
  const candidate = item && shared && { workspace: item.issue.project_scope.workspace_dir, issueUrl: item.presentation.url, issue: item.issue };
  const restoreTarget = isVaultRestoreTarget(candidate) ? candidate : null;
  async function openOriginal(): Promise<void> {
    if (!restoreTarget || openingOriginal || busy || loading) return;
    setOpeningOriginal(true);
    setOriginalError(null);
    try { await window.akra.vaultRestore.open(restoreTarget); }
    catch { setOriginalError(t("kernel.originalNotOpened")); }
    finally { setOpeningOriginal(false); }
  }
  // 처음 읽었을 때 실행 기록이 있거나 결정이 모두 끝났으면 진행을, 아니면 이슈 내용을 보인다. 그 뒤에는 사람이 고를 때만 바뀐다.
  const [tab, setTab] = useState<DetailTab | null>(null);
  if (current && tab === null) setTab(current.execution || (current.decision_history?.length && !current.open_decisions?.length) ? "progress" : "content");
  const [openHistory, setOpenHistory] = useState<ReadonlySet<string>>(new Set());
  // 다시 읽는 동안 내용이 사라진다. 돌아오면 보던 자리로 되돌린다.
  const scroll = useRef<HTMLDivElement>(null);
  const place = useRef(0);
  const shown = current !== null;
  useLayoutEffect(() => { if (shown && scroll.current) scroll.current.scrollTop = place.current; }, [shown]);
  const requests = current?.comment_requests ?? [];
  const canApply = (record: CommentRequest) => record.status === "pending" && record.kind !== "approve" && onConfirmCommentRequest !== undefined;
  const commentRequest = (record: CommentRequest) => (
    <li key={record.comment_id}>
      <T k="kernel.commentBy" values={{ command: <code>/akra {record.kind}</code>, author: record.author_id, comment: record.comment_id }} />
      {record.status && <> · {COMMENT_STATUS[record.status]}</>}
      {canApply(record) && <button type="button" className="issues-action-button" disabled={busy || loading} onClick={() => void onConfirmCommentRequest?.(record.comment_id)}>{t("kernel.applyRequest")}</button>}
      {record.status === "applied" && record.receipt && sameIssue(record.receipt.issue, selectedIssue) &&
        <span> · <T k="kernel.receiptNumber" values={{ id: <code>{record.receipt.command_id}</code> }} /></span>}
    </li>
  );
  const pending = requests.filter(canApply);
  const recorded = requests.filter((record) => !canApply(record));
  return (
    <article className="issues-detail" aria-label={t("kernel.issueDetail")} data-testid="issues-detail" aria-busy={loading}>
      <div className="issues-detail-toolbar">
        <button type="button" className="issues-back" onClick={onBack} data-testid="issues-detail-back"><Icon name="chevronLeft" size={14} />{t("kernel.list")}</button>
        {item && <>
          <span className="issues-number">{item.presentation.number == null ? t("kernel.numberUnknown") : `#${item.presentation.number}`}</span>
          <span className="issues-status" data-status={item.presentation.status.code}>{kernelTextOf(`issueStatus.${item.presentation.status.code}`, item.presentation.status.label)}</span>
          {item.presentation.url && <button type="button" className="icon-button" title={t("kernel.openInBrowser")} aria-label={t("kernel.openInBrowser")} onClick={() => onOpenUrl(item.presentation.url!)} data-testid="issues-detail-external"><Icon name="popOut" size={14} /></button>}
        </>}
        <button type="button" className="icon-button" title={t("kernel.refreshDetail")} aria-label={t("kernel.refreshDetail")} disabled={loading} onClick={() => void onRefresh()} data-testid="issue-execution-refresh"><Icon name="refresh" size={15} /></button>
      </div>
      {children}
      <div className="issues-scroll" ref={scroll} onScroll={(event) => { if (shown) place.current = event.currentTarget.scrollTop; }}>
      {error && <p className="issues-inline-notice error" role="alert" data-testid="issues-detail-error">{error}</p>}
      {loading && <p className="issues-inline-notice muted" role="status" data-testid="issues-detail-loading">{t("kernel.checkingDetail")}</p>}
      {!loading && stale && !error && <p className="issues-inline-notice muted" role="status">{t("kernel.refreshForDetail")}</p>}
      {!loading && !stale && detail?.status === "not_found" && <p className="issues-inline-notice muted" role="status">{t("kernel.issueNotHere")}</p>}
      {!loading && !stale && detail?.status === "unavailable" && <p className="issues-inline-notice error" role="alert">{t("kernel.detailUnreadable")}</p>}
      {form && (
        <div className="issues-detail-body">
          <div className="issues-detail-lead">
            {item && <h2 data-testid="issues-detail-title">{item.presentation.title ?? t("kernel.titleUnknown")}</h2>}
            {item && <p className="issues-detail-reason">{issueReasonText(item.presentation.reason)}</p>}
            <IssueDecisionCards decisions={form.open_decisions ?? []} asOfUnixMs={form.as_of_unix_ms} busy={busy} stale={stale} onAnswer={onAnswer} drafts={new Map(drafts.decisions)} onDraftChange={(key, draft) =>
              saveDrafts({ ...drafts, decisions: [...drafts.decisions.filter(([other]) => other !== key), [key, draft]] })} />
            {pending.length > 0 && <section aria-label={t("kernel.requestsToApply")} className="issues-detail-section issues-comment-requests">
              <h3>{t("kernel.requestsToApply")}</h3>
              <p className="issues-section-description">{t("kernel.commentNoApproval")}</p>
              <ul>{pending.map(commentRequest)}</ul>
            </section>}
          </div>
          {item && current && <div className="issues-detail-rest">
            <nav className="issues-tabs" aria-label={t("kernel.detailViews")}>
              {DETAIL_TABS.map(({ id, label }) => <button type="button" key={id} aria-pressed={tab === id} onClick={() => setTab(id)} data-testid={"issue-detail-tab-" + id}>{label}{id === "triage" && item.triage?.stale ? ` · ${t("common.needsCheck")}` : ""}</button>)}
            </nav>
            <div hidden={tab !== "progress"}>
              <IssueExecutionTracking execution={current.execution} feedback={current.feedback} timeline={current.timeline} onOpenUrl={onOpenUrl} />
              <IssueDecisionHistory decisions={current.open_decisions ?? []} history={current.decision_history} opened={openHistory} onToggle={(id, open) => setOpenHistory((previous) => {
                if (previous.has(id) === open) return previous;
                const next = new Set(previous);
                if (open) next.add(id); else next.delete(id);
                return next;
              })} />
              {recorded.length > 0 && <section aria-label={t("kernel.recordedRequests")} className="issues-detail-section issues-comment-requests">
                <h3>{t("kernel.recordedRequests")}</h3>
                <p className="issues-section-description">{t("kernel.recordedHint")}</p>
                <ul>{recorded.map(commentRequest)}</ul>
              </section>}
            </div>
            <section className="issues-detail-section" aria-label={t("kernel.sharedCopy")} hidden={tab !== "content"}>
              {restoreTarget && <button type="button" className="issues-back" disabled={busy || loading || openingOriginal} onClick={() => void openOriginal()} data-testid="issues-detail-original">{t("kernel.showOriginal")}</button>}
              {originalError && <p className="issues-inline-notice error" role="alert">{originalError}</p>}
              {shared ? (
                <div className="issues-shared-copy" data-testid="issues-shared-copy">
                  {shared.body ? <Markdown text={shared.body} /> : <p className="muted">{t("kernel.copyEmpty")}</p>}
                </div>
              ) : (
                <p className="issues-inline-notice muted" data-testid="issues-shared-unavailable">
                  {item.current.status === "unknown" ? t("kernel.copyUnconfirmed") : item.current.status === "not_yet_observed" ? t("kernel.copyNotSeen") : t("kernel.copyNotShared")}
                </p>
              )}
            </section>
            <div hidden={tab !== "triage"}><IssueTriageView triage={item.triage} /></div>
          </div>}
        </div>
      )}
      </div>
      {form && <IssueInterventions detail={form} busy={busy} stale={stale} onIntervene={onIntervene} onOpenConversation={onOpenConversation} draft={{ message, steering, cancelling }} onDraftChange={(draft, submitted) => {
        // 늦은 성공은 새 입력이나 다시 연 확인 폼을 덮지 않는다. 그사이에 패널을 닫았어도 보낸 지시는 지운다.
        const latest = formDraft<IssueDrafts>(draftKey) ?? NO_DRAFTS;
        if (!submitted || (latest.steer?.basis === basis && latest.steer.message === submitted.message)) {
          saveDrafts({ ...latest, steer: draft.message ? { basis, message: draft.message } : null });
        }
        setControls((previous) => submitted && previous !== controls ? previous : { basis, steering: draft.steering, cancelling: draft.cancelling });
      }} />}
    </article>
  );
}

const COMMENT_STATUS = {
  pending: t("kernel.commentPending"), applying: t("kernel.commentApplying"), applied: t("kernel.commentApplied"),
  expired: t("kernel.expired"), stale: t("kernel.commentStale"), uncertain: t("kernel.commentUncertain"), display_only: t("kernel.commentDisplay"),
} as const;
