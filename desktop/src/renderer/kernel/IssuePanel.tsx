// 서버가 만든 목록·상세·관찰 보고·정책 표시값을 읽는 이슈 패널이다 (#2539, #2542).
import { useEffect, useState } from "react";
import { Icon } from "../design/icons";
import { useViewingLocation } from "../conversation/viewingLocation";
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
  invalid_request: "이슈 조회 요청을 처리할 수 없습니다.",
  unsupported_provider: "이 이슈 공급자를 아직 지원하지 않습니다.",
  invalid_cursor: "수집 위치를 다시 확인해야 합니다.",
  provider_unavailable: "이슈 공급자에 연결하지 못했습니다.",
  malformed_response: "이슈 공급자의 응답을 확인할 수 없습니다.",
  identity_mismatch: "연결된 저장소의 신원을 확인할 수 없습니다.",
  metadata_incomplete: "이슈의 메타데이터를 모두 확인하지 못했습니다.",
  feedback_unconfirmed: "이슈의 진행 표시가 반영됐는지 확인이 필요합니다.",
};

/** 닫힌 수집 오류 코드의 표시 문구다. 목록의 상태나 재시도 여부를 판단하지 않는다. */
function collectionFailureText(failure: IssueCollectionFailureState): string {
  switch (failure.kind) {
    case "origin_unavailable":
      return "연결할 GitHub 저장소를 확인하지 못했습니다.";
    case "policy_unavailable":
      return "이슈 공개 정책을 읽지 못했습니다.";
    case "source":
      return SOURCE_FAILURE_TEXT[failure.reason];
  }
}

function successTime(value: number | null | undefined): string {
  if (value === null || value === undefined) return "아직 없음";
  const time = new Date(value);
  if (Number.isNaN(time.valueOf())) return "시각을 확인할 수 없습니다.";
  return new Intl.DateTimeFormat("ko-KR", { dateStyle: "medium", timeStyle: "short" }).format(time);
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
  const title = shown.title ?? "제목을 확인할 수 없습니다.";
  return (
    <li className="issues-row" data-testid="issues-row">
      <div className="issues-row-heading">
        <button type="button" className="issues-title" onClick={() => void onSelectIssue(item.issue)} aria-label={title + ", 상세 보기"} data-testid="issues-title">{title}</button>
        {shown.url && <button type="button" className="icon-button issues-external" title="브라우저에서 열기" aria-label={title + ", 브라우저에서 열기"} onClick={() => onOpenUrl(shown.url!)} data-testid="issues-external"><Icon name="popOut" size={14} /></button>}
      </div>
      <div className="issues-row-facts">
        <span className="issues-number" data-testid="issues-number">{shown.number == null ? "번호 미확인" : `#${shown.number}`}</span>
        <span className="issues-status" data-testid="issues-status" data-status={shown.status.code}>{shown.status.label}</span>
        <span className="issues-reason" title={shown.reason.summary} data-testid="issues-reason">{shown.reason.summary}</span>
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
  const refreshLabel = view === "policy" ? "정책 새로 고침" : selected ? "이슈 상세 새로 고침" : view === "report" ? "관찰 보고 새로 고침" : "이슈 목록 새로 고침";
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
          {kernel.message ?? "커널에 연결하는 중…"}
        </p>
      )}
      {!quietPause && pauseControl}
      {(["start", "arbiter"] as const).map((lane) => {
        const wait = automation?.account_quota?.[lane];
        if (!wait?.hold) return null;
        const message = { exhausted: "계정 사용 한도에 도달했습니다.", unknown: "계정 사용 한도를 확인하지 못했습니다.", retry_queued: "계정 사용 한도를 다시 확인할 예정입니다." }[wait.hold];
        return <p key={lane} className="issues-quota" role="status">
          <span>{lane === "start" ? "자동 시작" : "자동 중재"}: {message}</span>
          {onRetryQuota && <button type="button" className="issues-action-button" disabled={!attached || busy || wait.hold === "retry_queued"}
            onClick={() => void onRetryQuota(lane, wait.revision)}>한도 다시 확인</button>}
        </p>;
      })}
      {attached && kernel.message && <p className="issues-notice warning">{kernel.message}</p>}
      {issues.error && <p className="issues-notice error" role="alert" data-testid="issues-error">{issues.error}</p>}
      {notice && <p className="issues-notice" role="status" data-testid="issues-command-notice">{notice}</p>}
      {automation?.last_failure && !unconnected && <p className="issues-notice error" role="alert" data-testid="issues-error">수집 오류: {collectionFailureText(automation.last_failure)}</p>}
      {issues.automation?.status === "unavailable" && <p className="issues-notice error" role="alert" data-testid="issues-error">수집 설정을 읽을 수 없습니다. 새로 고침으로 다시 확인하세요.</p>}
    </div>
  );

  return (
    <section className="issues-panel" aria-label="저장소 이슈" data-testid="issues-panel">
      {kernel.workspace === null ? (
        <div className="issues-empty" data-testid="issues-workspace-empty">
          <Icon name="folder" size={24} />
          <strong>저장소의 이슈를 확인하세요</strong>
          <p>대화를 열면 그 작업 폴더에 연결된 이슈를 보여 줍니다.</p>
        </div>
      ) : (
        selected ? (
          <IssueDetail selectedIssue={selected} detail={issues.detail} loading={issues.detailLoading || (!attached && kernel.phase !== "failed")} stale={issues.detailStale} error={issues.detailError} busy={busy} onAnswer={onAnswerDecision} onIntervene={onIntervene} onConfirmCommentRequest={onConfirmCommentRequest} onOpenConversation={onOpenConversation} onRefresh={onRefreshDetail} onBack={onClearIssueSelection} onOpenUrl={onOpenUrl}>{notices}</IssueDetail>
        ) : <>
          <header className="issues-header">
            <nav className="issues-tabs" aria-label="이슈 보기">
              <button type="button" aria-pressed={view === "list"} onClick={() => { setView("list"); onClearIssueSelection(); }} data-testid="issues-list-tab">목록</button>
              <button type="button" aria-pressed={view === "report"} onClick={() => setView("report")} data-testid="issues-report-tab">관찰 보고</button>
              <button type="button" aria-pressed={view === "policy"} onClick={() => setView("policy")} data-testid="issues-policy-tab">자동화 설정</button>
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
                  : <span>{unconnected ? "연결된 저장소 없음" : "저장소 연결 확인 전"}</span>}
                <span>{issues.commandPending === "mode" ? "수집 설정 저장 중…" : !automation ? "수집 상태 확인 중" : automation.mode === "off" ? "수집 꺼짐" : "수집 켜짐"}</span>
                {autonomy?.status === "ready" && <span>자율 수준 {ISSUE_AUTONOMY_LABEL[autonomy.effective_level] ?? autonomy.effective_level}</span>}
                {autonomy?.status === "policy_blocked" && <span className="warning">정책 확인 필요</span>}
                <span>마지막 수집 <span data-testid="issues-last-success">{successTime(automation?.last_success_at_ms)}</span></span>
              </p>
              {automation?.mode === "off" ? (
                <button type="button" className="issues-action-button" disabled={!attached || busy} onClick={() => changeMode("observe")} data-testid="issues-collect-on">수집 켜기</button>
              ) : (
                <button type="button" className="issues-action-button" disabled={!attached || !automation || busy || automation.collecting === true} onClick={() => void onSync()} data-testid="issues-sync">
                  {issues.commandPending === "sync" ? "요청하는 중…" : automation?.collecting ? "수집 중…" : "지금 동기화"}
                </button>
              )}
              {quietPause && pauseControl}
            </div>
          )}
          {notices}
          <div className="issues-scroll" aria-busy={view === "policy" ? issues.policyLoading : issues.loading || issues.stale}>
            {view !== "policy" && issues.page?.status === "unavailable" && <p className="issues-notice error" role="alert" data-testid="issues-error">이슈 목록을 읽을 수 없습니다. 새로 고침으로 다시 확인하세요.</p>}
            {view !== "policy" && (issues.loading || issues.stale) && <p className="issues-notice muted" role="status">이슈 목록을 확인하는 중…</p>}
            {view === "list" && page && page.items.length === 0 && (
              <div className="issues-empty">
                <Icon name="eye" size={24} />
                {unconnected ? <>
                  <strong data-testid="issues-unconnected">연결할 GitHub 저장소를 찾지 못했습니다</strong>
                  <p>GitHub 원격(origin)이 있는 Git 저장소에서 이슈를 모읍니다. 원격을 더했거나 이미 있으면 다시 동기화하세요.</p>
                </> : <>
                  <strong>아직 수집한 이슈가 없습니다</strong>
                  <p>{automation?.mode === "off" ? "수집을 켜면" : "동기화하면"} 연결된 저장소의 이슈를 확인할 수 있습니다.</p>
                </>}
              </div>
            )}
            {view === "list" && page?.groups.map((group) => (
              <section className="issues-group" key={group.id} aria-label={group.label} data-testid="issues-group">
                <h3 data-testid="issues-group-title">{group.label}<span>{group.item_indices.length}</span></h3>
                <ul>
                  {group.item_indices.map((index) => {
                    const item = page.items[index];
                    return item ? <IssueRow key={JSON.stringify(item.issue)} item={item} onSelectIssue={onSelectIssue} onOpenUrl={onOpenUrl} /> : <li key={index} className="issues-notice error" role="alert">목록 항목을 확인할 수 없습니다. 새로 고침으로 다시 확인하세요.</li>;
                  })}
                </ul>
              </section>
            ))}
            {view === "report" && <IssueObserveReport report={page?.report} />}
            {view === "policy" && <IssuePolicy key={kernel.workspace} policy={issues.policy} loading={issues.policyLoading} error={issues.policyError} onOpenFile={onOpenPolicyFile}>
              <h2>수집과 자율 수준</h2>
              <label className="issues-mode-label">
                <span>수집</span>
                <select aria-label="이슈 수집" value={automation?.mode ?? ""} disabled={!attached || !automation || busy} onChange={(event) => changeMode(event.target.value)} data-testid="issues-mode">
                  {!automation && <option value="" disabled>확인 중</option>}
                  <option value="off">끄기</option>
                  <option value="observe">켜기</option>
                </select>
              </label>
              <IssueAutonomyControl autonomy={autonomy} connected={attached} busy={busy} onChange={onSetAutonomy} />
            </IssuePolicy>}
          </div>

          {view === "list" && paged && (
            <footer className="issues-pagination">
              <span data-testid="issues-page-count">{issues.pageNumber}페이지{page ? ` · ${page.items.length}개` : ""}</span>
              <div>
                <button type="button" disabled={!attached || !issues.canGoBack || issues.loading || issues.stale} onClick={() => void onPreviousPage()} data-testid="issues-previous-page"><Icon name="chevronLeft" size={13} />이전</button>
                <button type="button" disabled={!attached || !page?.next_after || issues.loading || issues.stale} onClick={() => void onNextPage()} data-testid="issues-next-page">다음<Icon name="chevronRight" size={13} /></button>
              </div>
            </footer>
          )}
        </>
      )}
    </section>
  );
}
