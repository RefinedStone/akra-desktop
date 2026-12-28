// 서버가 만든 목록·상세·관찰 보고·정책 표시값을 읽는 이슈 패널이다 (#2539, #2542).
import { kernelTextOf, locale, t } from "../../shared/i18n";
import { issueReasonText } from "./kernelText";
import { useEffect, useState } from "react";
import { Icon } from "../design/icons";
import { useViewingLocation } from "../conversation/viewingLocation";
import { T } from "../design/T";
import { isBindingPauseQuiet } from "./issueBindingPause";
import { useDesktopStore } from "../session/desktopStore";
import { folderName } from "../sidebar/threadStatus";
import { IssueDetail } from "./IssueDetail";
import { ISSUE_DONE_NOTICE, type IssueDecisionAttention } from "./kernelConnection";
import { IssueBindingPauseControl } from "./IssueBindingPauseControl";
import { IssueAutonomyControl } from "./IssueAutonomyControl";
import { ISSUE_AUTONOMY_LABEL, type IssueAutonomyLevel, type IssueCommandOutcome, type IssueInterventionName } from "./issueInteractions";
import { IssueObserveReport } from "./IssueObserveReport";
import { IssuePolicy, type IssuePolicyFileScope } from "./IssuePolicy";
import type { IssueAutomationModeRecord, IssueCollectionFailureState, IssueEventProvider, IssueEventReference, IssueListItem, IssueQuotaLane, IssueSourceFailureState } from "./protocol";

const PROVIDER_LABEL: Record<IssueEventProvider, string> = { github: "GitHub", jira: "Jira", linear: "Linear" };

const SOURCE_FAILURE_TEXT: Record<IssueSourceFailureState, string> = {
  invalid_request: t("kernel.errorInvalidRequest"),
  unsupported_provider: t("kernel.errorProvider"),
  invalid_cursor: t("kernel.errorCursor"),
  provider_unavailable: t("kernel.errorUnavailable"),
  malformed_response: t("kernel.errorResponse"),
  identity_mismatch: t("kernel.errorIdentity"),
  metadata_incomplete: t("kernel.errorMetadata"),
  feedback_unconfirmed: t("kernel.errorFeedback"),
};

/** 닫힌 수집 오류 코드의 표시 문구다. 목록의 상태나 재시도 여부를 판단하지 않는다. */
function collectionFailureText(failure: IssueCollectionFailureState): string {
  switch (failure.kind) {
    case "origin_unavailable":
      return t("kernel.errorNoRepository");
    case "policy_unavailable":
      return t("kernel.errorPolicy");
    case "source":
      return SOURCE_FAILURE_TEXT[failure.reason];
  }
}

function successTime(value: number | null | undefined): string {
  if (value === null || value === undefined) return t("kernel.notYet");
  const time = new Date(value);
  if (Number.isNaN(time.valueOf())) return t("kernel.timeInvalid");
  return new Intl.DateTimeFormat(locale(), { dateStyle: "medium", timeStyle: "short" }).format(time);
}

interface IssuePanelProps {
  attentionTarget?: IssueDecisionAttention | null;
  onRefresh(): Promise<void>;
  onSelectIssue(issue: IssueEventReference): Promise<void>;
  onClearIssueSelection(): void;
  onRefreshDetail(): Promise<void>;
  onRefreshPolicy(): Promise<void>;
  onOpenPolicyFile(workspace: string, scope: IssuePolicyFileScope, expectedPath: string): Promise<void>;
  onNextPage(): Promise<void>;
  onPreviousPage(): Promise<void>;
  onSetMode(mode: IssueAutomationModeRecord): Promise<void>;
  onSync(): Promise<void>;
  onSetAutonomy(level: IssueAutonomyLevel): Promise<void>;
  onSetBindingPaused?(paused: boolean): Promise<void>;
  onRetryQuota?(lane: IssueQuotaLane, revision: number): Promise<void>;
  onAnswerDecision(decisionId: string, option: string, note: string, criteria?: import("./protocol").TaskAcceptanceCriterion[]): Promise<void>;
  onIntervene(action: IssueInterventionName, message?: string, confirm?: boolean): Promise<IssueCommandOutcome>;
  onConfirmCommentRequest?(commentId: string): Promise<IssueCommandOutcome>;
  onOpenConversation(): Promise<void>;
  onOpenUrl(url: string): void;
}

function IssueRow({ item, onSelectIssue, onOpenUrl }: { item: IssueListItem; onSelectIssue: IssuePanelProps["onSelectIssue"]; onOpenUrl: IssuePanelProps["onOpenUrl"] }) {
  const shown = item.presentation;
  const title = shown.title ?? t("kernel.titleUnknown");
  const reason = issueReasonText(shown.reason);
  return (
    <li className="issues-row" data-testid="issues-row">
      <div className="issues-row-heading">
        <button type="button" className="issues-title" onClick={() => void onSelectIssue(item.issue)} aria-label={t("kernel.titleDetails", { title })} data-testid="issues-title">{title}</button>
        {shown.url && <button type="button" className="icon-button issues-external" title={t("kernel.openInBrowser")} aria-label={t("kernel.titleInBrowser", { title })} onClick={() => onOpenUrl(shown.url!)} data-testid="issues-external"><Icon name="popOut" size={14} /></button>}
      </div>
      <div className="issues-row-facts">
        <span className="issues-number" data-testid="issues-number">{shown.number == null ? t("kernel.numberUnknown") : `#${shown.number}`}</span>
        <span className="issues-status" data-testid="issues-status" data-status={shown.status.code}>{kernelTextOf(`issueStatus.${shown.status.code}`, shown.status.label)}</span>
        <span className="issues-reason" title={reason} data-testid="issues-reason">{reason}</span>
      </div>
    </li>
  );
}

export function IssuePanel({ attentionTarget = null, onRefresh, onSelectIssue, onClearIssueSelection, onRefreshDetail, onRefreshPolicy, onOpenPolicyFile, onNextPage, onPreviousPage, onSetMode, onSync, onSetAutonomy, onSetBindingPaused, onRetryQuota, onAnswerDecision, onIntervene, onConfirmCommentRequest, onOpenConversation, onOpenUrl }: IssuePanelProps) {
  const [view, setView] = useState<"list" | "report" | "policy">("list");
  // 알림은 상세 보기로 이동하지만 같은 저장소의 패널과 사용자 초안을 다시 만들지 않는다.
  useEffect(() => { if (attentionTarget) setView("list"); }, [attentionTarget]);
  const kernel = useDesktopStore((state) => state.kernel);
  const issues = kernel.issues;
  const automation = issues.automation?.status === "ready" ? issues.automation : null;
  // 무효화된 페이지의 과거 제목을 새 관찰 결과처럼 보여 주지 않는다.
  const page = !issues.stale && issues.page?.status === "ready" ? issues.page : null;
  // 연결한 적이 없고 원격도 찾지 못한 폴더이다. 흔한 상태라서 오류 대신 빈 목록 자리에 이유를 쓴다.
  // 커널은 원격이 없는 것과 읽지 못한 것을 나누지 않는다. 글이 둘 다에 맞아야 한다.
  const unconnected = automation?.last_failure?.kind === "origin_unavailable" && !automation.binding && page?.items.length === 0;
  const selected = view === "list" ? issues.selectedIssue : null;
  const paged = issues.canGoBack || (issues.page?.status === "ready" && issues.page.next_after != null);
  const known = [...(issues.detail?.status === "ready" ? [issues.detail.item] : []), ...(issues.page?.status === "ready" ? issues.page.items : [])]
    .find((item) => item.issue.issue_id === selected?.issue_id && item.issue.repository_id === selected.repository_id);
  useViewingLocation("issues", selected
    ? { kind: "issue", provider: selected.provider, repositoryId: selected.repository_id, issueId: selected.issue_id, number: known?.presentation.number ?? null } : null);
  // 성공 알림은 화면을 옮기면 숨긴다. 그 뒤에 온 새 알림은 보인다. 결과를 모르는 요청의 알림은 화면을 옮겨도 남는다.
  const place = selected ? `${selected.provider}/${selected.repository_id}/${selected.issue_id}` : view;
  const [noticeLeft, setNoticeLeft] = useState(false);
  useEffect(() => setNoticeLeft(true), [place]);
  useEffect(() => setNoticeLeft(false), [issues.notice]);
  const notice = noticeLeft && issues.notice === ISSUE_DONE_NOTICE ? null : issues.notice;
  const attached = kernel.phase === "attached";
  const refresh = view === "policy" ? onRefreshPolicy : selected ? onRefreshDetail : onRefresh;
  const refreshing = view === "policy" ? issues.policyLoading : selected ? issues.detailLoading : issues.loading;
  const refreshLabel = view === "policy" ? t("kernel.refreshPolicy") : selected ? t("kernel.refreshDetail") : view === "report" ? t("kernel.refreshReport") : t("kernel.refreshIssues");
  const busy = issues.commandPending !== null;
  const connectedFolder = automation?.binding?.project_scope.workspace_dir ?? kernel.workspace;
  const pause = automation?.binding_pause;
  const pauseControl = automation?.binding_id && pause ? <IssueBindingPauseControl state={pause} connected={attached} busy={busy} onChange={onSetBindingPaused} /> : null;
  const quietPause = isBindingPauseQuiet(pause);
  const autonomy = automation?.autonomy;
  const changeMode = (value: string) => {
    if (value === "off" || value === "observe") void onSetMode(value);
  };

  // 스크롤 밖에 둔다. 아래쪽에서 누른 단추의 결과도 바로 보인다.
  const notices = (
    <div className="issues-notices">
      {!attached && (
        <p className={kernel.phase === "failed" ? "issues-notice error" : "issues-notice muted"} role={kernel.phase === "failed" ? "alert" : "status"} data-testid="issues-connection">
          {kernel.message ?? t("kernel.connecting")}
        </p>
      )}
      {!quietPause && pauseControl}
      {(["start", "arbiter"] as const).map((lane) => {
        const wait = automation?.account_quota?.[lane];
        if (!wait?.hold) return null;
        const message = { exhausted: t("kernel.quotaExhausted"), unknown: t("kernel.quotaUnknown"), retry_queued: t("kernel.quotaQueued") }[wait.hold];
        return <p key={lane} className="issues-quota" role="status">
          <span>{lane === "start" ? t("kernel.autoStart") : t("kernel.autoArbiter")}: {message}</span>
          {onRetryQuota && <button type="button" className="issues-action-button" disabled={!attached || busy || wait.hold === "retry_queued"}
            onClick={() => void onRetryQuota(lane, wait.revision)}>{t("kernel.checkQuota")}</button>}
        </p>;
      })}
      {attached && kernel.message && <p className="issues-notice warning">{kernel.message}</p>}
      {issues.error && <p className="issues-notice error" role="alert" data-testid="issues-error">{issues.error}</p>}
      {notice && <p className="issues-notice" role="status" data-testid="issues-command-notice">{notice}</p>}
      {automation?.last_failure && !unconnected && <p className="issues-notice error" role="alert" data-testid="issues-error">{t("kernel.collectError", { reason: collectionFailureText(automation.last_failure) })}</p>}
      {issues.automation?.status === "unavailable" && <p className="issues-notice error" role="alert" data-testid="issues-error">{t("kernel.collectUnreadable")}</p>}
    </div>
  );

  return (
    <section className="issues-panel" aria-label={t("kernel.repositoryIssues")} data-testid="issues-panel">
      {kernel.workspace === null ? (
        <div className="issues-empty" data-testid="issues-workspace-empty">
          <Icon name="folder" size={24} />
          <strong>{t("kernel.issuesIntro")}</strong>
          <p>{t("kernel.issuesIntroHint")}</p>
        </div>
      ) : (
        selected ? (
          <IssueDetail selectedIssue={selected} detail={issues.detail} loading={issues.detailLoading || (!attached && kernel.phase !== "failed")} stale={issues.detailStale} error={issues.detailError} busy={busy} onAnswer={onAnswerDecision} onIntervene={onIntervene} onConfirmCommentRequest={onConfirmCommentRequest} onOpenConversation={onOpenConversation} onRefresh={onRefreshDetail} onBack={onClearIssueSelection} onOpenUrl={onOpenUrl}>{notices}</IssueDetail>
        ) : <>
          <header className="issues-header">
            <nav className="issues-tabs" aria-label={t("kernel.issueViews")}>
              <button type="button" aria-pressed={view === "list"} onClick={() => { setView("list"); onClearIssueSelection(); }} data-testid="issues-list-tab">{t("kernel.list")}</button>
              <button type="button" aria-pressed={view === "report"} onClick={() => setView("report")} data-testid="issues-report-tab">{t("kernel.observeReport")}</button>
              <button type="button" aria-pressed={view === "policy"} onClick={() => setView("policy")} data-testid="issues-policy-tab">{t("kernel.automationSettings")}</button>
            </nav>
            <button type="button" className="icon-button" title={refreshLabel} aria-label={refreshLabel} disabled={!attached || refreshing} onClick={() => void refresh()} data-testid="issues-refresh">
              <Icon name="refresh" size={15} />
            </button>
          </header>
          {view === "list" && (
            <div className="issues-line">
              <p aria-live="polite">
                {automation?.binding
                  ? <span title={connectedFolder ?? undefined}>{PROVIDER_LABEL[automation.binding.provider]} · {connectedFolder ? folderName(connectedFolder) : automation.binding.server_id}</span>
                  : <span>{unconnected ? t("kernel.noRepository") : t("kernel.repositoryUnchecked")}</span>}
                <span>{issues.commandPending === "mode" ? t("kernel.collectSaving") : !automation ? t("kernel.collectChecking") : automation.mode === "off" ? t("kernel.collectOff") : t("kernel.collectOn")}</span>
                {autonomy?.status === "ready" && <span>{t("kernel.autonomyLevel", { level: ISSUE_AUTONOMY_LABEL[autonomy.effective_level] ?? autonomy.effective_level })}</span>}
                {autonomy?.status === "policy_blocked" && <span className="warning">{t("kernel.policyCheck")}</span>}
                <span><T k="kernel.lastCollected" values={{ time: <span data-testid="issues-last-success">{successTime(automation?.last_success_at_ms)}</span> }} /></span>
              </p>
              {automation?.mode === "off" ? (
                <button type="button" className="issues-action-button" disabled={!attached || busy} onClick={() => changeMode("observe")} data-testid="issues-collect-on">{t("kernel.turnOnCollect")}</button>
              ) : (
                <button type="button" className="issues-action-button" disabled={!attached || !automation || busy || automation.collecting === true} onClick={() => void onSync()} data-testid="issues-sync">
                  {issues.commandPending === "sync" ? t("kernel.requesting") : automation?.collecting ? t("kernel.collecting") : t("kernel.syncNow")}
                </button>
              )}
              {quietPause && pauseControl}
            </div>
          )}
          {notices}
          <div className="issues-scroll" aria-busy={view === "policy" ? issues.policyLoading : issues.loading || issues.stale}>
            {view !== "policy" && issues.page?.status === "unavailable" && <p className="issues-notice error" role="alert" data-testid="issues-error">{t("kernel.issuesUnreadable")}</p>}
            {view !== "policy" && (issues.loading || issues.stale) && <p className="issues-notice muted" role="status">{t("kernel.readingIssues")}</p>}
            {view === "list" && page && page.items.length === 0 && (
              <div className="issues-empty">
                <Icon name="eye" size={24} />
                {unconnected ? <>
                  <strong data-testid="issues-unconnected">{t("kernel.noGithub")}</strong>
                  <p>{t("kernel.noGithubHint")}</p>
                </> : <>
                  <strong>{t("kernel.noIssues")}</strong>
                  <p>{automation?.mode === "off" ? t("kernel.noIssuesOff") : t("kernel.noIssuesSync")}</p>
                </>}
              </div>
            )}
            {view === "list" && page?.groups.map((group) => (
              <section className="issues-group" key={group.id} aria-label={kernelTextOf(`issueGroup.${group.id}`, group.label)} data-testid="issues-group">
                <h3 data-testid="issues-group-title">{kernelTextOf(`issueGroup.${group.id}`, group.label)}<span>{group.item_indices.length}</span></h3>
                <ul>
                  {group.item_indices.map((index) => {
                    const item = page.items[index];
                    return item ? <IssueRow key={JSON.stringify(item.issue)} item={item} onSelectIssue={onSelectIssue} onOpenUrl={onOpenUrl} /> : <li key={index} className="issues-notice error" role="alert">{t("kernel.itemUnreadable")}</li>;
                  })}
                </ul>
              </section>
            ))}
            {view === "report" && <IssueObserveReport report={page?.report} />}
            {view === "policy" && <IssuePolicy key={kernel.workspace} policy={issues.policy} loading={issues.policyLoading} error={issues.policyError} onOpenFile={onOpenPolicyFile}>
              <h2>{t("kernel.collectAndAutonomy")}</h2>
              <label className="issues-mode-label">
                <span>{t("kernel.collection")}</span>
                <select aria-label={t("kernel.issueCollection")} value={automation?.mode ?? ""} disabled={!attached || !automation || busy} onChange={(event) => changeMode(event.target.value)} data-testid="issues-mode">
                  {!automation && <option value="" disabled>{t("kernel.checking")}</option>}
                  <option value="off">{t("kernel.modeOff")}</option>
                  <option value="observe">{t("kernel.modeOn")}</option>
                </select>
              </label>
              <IssueAutonomyControl autonomy={autonomy} connected={attached} busy={busy} onChange={onSetAutonomy} />
            </IssuePolicy>}
          </div>

          {view === "list" && paged && (
            <footer className="issues-pagination">
              <span data-testid="issues-page-count">{page ? t("kernel.pageItems", { page: issues.pageNumber, count: page.items.length }) : t("kernel.page", { page: issues.pageNumber })}</span>
              <div>
                <button type="button" disabled={!attached || !issues.canGoBack || issues.loading || issues.stale} onClick={() => void onPreviousPage()} data-testid="issues-previous-page"><Icon name="chevronLeft" size={13} />{t("kernel.previousPage")}</button>
                <button type="button" disabled={!attached || !page?.next_after || issues.loading || issues.stale} onClick={() => void onNextPage()} data-testid="issues-next-page">{t("kernel.nextPage")}<Icon name="chevronRight" size={13} /></button>
              </div>
            </footer>
          )}
        </>
      )}
    </section>
  );
}
