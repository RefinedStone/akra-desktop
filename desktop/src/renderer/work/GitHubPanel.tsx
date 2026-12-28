// GitHub 업무 패널이다 (R4). 저장소별로 묶은 내 PR(CI, 해결 안 된 리뷰)과 나에게 온 리뷰 요청을 보여 준다. 열 때와 "새로 고침" 때만 읽고, 읽는 동안 앞의 목록을 둔다.
// "스레드로 넘기기" 는 충돌, 실패한 CI 검사, 해결되지 않은 리뷰 코멘트, 마지막 커밋 뒤의 글로 새 스레드를 만들고 입력창만 채운다. 리뷰 요청이면
// 리뷰를 부탁하는 글이다. 보내기는 사용자가 한다.
import type { GitHubBridge, GitHubPullRequest } from "../../shared/bridge";
import { locale, t } from "../../shared/i18n";
import { relativeAge } from "../sidebar/threadStatus";
import { GhLoginButton } from "./GhLoginButton";
import { groupByRepository } from "./githubProjects";
import { useAction } from "./useAction";
import { useLastRead } from "./useLastRead";

const CHECK_LABEL: Record<string, string> = { SUCCESS: t("work.ciPassed"), FAILURE: t("work.ciFailed"), ERROR: t("work.ciError"), PENDING: t("work.ciRunning"), EXPECTED: t("work.ciWaiting") };

function PullRequestRow({
  pull,
  github,
  grouped = false,
  review = false,
  onHandOff,
}: {
  pull: GitHubPullRequest;
  /** 저장소 이름이 묶음의 제목에 있다. */
  grouped?: boolean;
  /** 나에게 온 리뷰 요청이다. 할 일이 언제나 있다. */
  review?: boolean;
  github: GitHubBridge;
  onHandOff?(pull: GitHubPullRequest): Promise<void>;
}) {
  const { busy, error, run } = useAction();
  const handOff = () => run(async () => onHandOff?.(pull));
  const needsWork = (pull.unresolvedThreads ?? 0) + pull.newComments > 0 || pull.checks === "FAILURE" || pull.checks === "ERROR" || pull.conflict;
  return (
    <li className="work-item" data-testid="github-pull">
      <button type="button" className="work-link" onClick={() => github.openExternal(pull.url)} title={pull.url}>
        {pull.title}
      </button>
      <div className="work-meta">
        <span className="muted">
          {grouped ? "" : pull.repository}#{pull.number}{pull.author && ` · ${pull.author}`}
          {pull.updatedAt && <span title={t("work.lastChange", { time: new Date(pull.updatedAt).toLocaleString(locale()) })}> · {relativeAge(Date.parse(pull.updatedAt) / 1000, Date.now())}</span>}
        </span>
        {pull.isDraft && <span className="work-badge">{t("work.draft")}</span>}
        {pull.conflict && <span className="work-badge checks-failure" title={t("work.conflictHint")}>{t("work.conflict")}</span>}
        {pull.checks && <span className={`work-badge checks-${pull.checks.toLowerCase()}`}>{CHECK_LABEL[pull.checks] ?? pull.checks}</span>}
        {pull.unresolvedThreads !== null && pull.unresolvedThreads > 0 && (
          <span className="work-badge" data-testid="github-unresolved">
            {t("work.reviewCount", { count: pull.unresolvedThreads })}
          </span>
        )}
        {pull.newComments > 0 && (
          <span className="work-badge" title={t("work.newCommentsHint")} data-testid="github-new-comments">
            {t("work.newComments", { count: pull.newComments })}
          </span>
        )}
        {onHandOff && (review || needsWork) && (
          <button type="button" title={review ? t("work.reviewToThreadHint") : undefined} onClick={() => void handOff()} disabled={busy} data-testid="github-hand-off">
            {busy ? t("common.loading") : t("work.toThread")}
          </button>
        )}
      </div>
      {error && <div className="error">{error}</div>}
    </li>
  );
}

export function GitHubPanel({ github, onHandOff, onReview, currentRepository, onCreate }: {
  github: GitHubBridge;
  onHandOff(pull: GitHubPullRequest): Promise<void>;
  onReview(pull: GitHubPullRequest): Promise<void>;
  currentRepository?: string | null;
  onCreate?(): Promise<void>;
}) {
  const createAction = useAction();
  const { value: summary, failure, reading, refresh, scroll } = useLastRead("github", () => github.summary());

  const requests = summary?.reviewRequests ?? [];
  const requestSection = (
    <section className="work-section">
      <h3>{t("work.reviewRequests", { count: requests.length })}</h3>
      {requests.length === 0 && <p className="muted">{t("work.noReviewRequests")}</p>}
      <ul>
        {requests.map((pull) => (
          <PullRequestRow key={pull.url} pull={pull} github={github} review onHandOff={onReview} />
        ))}
      </ul>
    </section>
  );

  return (
    <aside className="work-panel" data-testid="github-panel">
      <div className="work-header">
        <strong>GitHub</strong>
        {summary && <span className="muted">{summary.login}</span>}
        <span className="work-actions">
          {onCreate && <button type="button" disabled={!currentRepository || createAction.busy}
            title={currentRepository ? t("work.newIssueIn", { repository: currentRepository }) : t("work.chooseFolderFirst")}
            onClick={() => void createAction.run(onCreate)} data-testid="github-create-issue">{t("work.newIssue")}</button>}
          <button type="button" onClick={refresh} disabled={reading}>
            {reading ? t("common.loading") : t("common.refresh")}
          </button>
        </span>
      </div>
      {createAction.error && <div className="error work-section">{createAction.error}</div>}
      {failure !== null && (
        <div className="error work-section" data-testid="github-error">
          {[t("work.githubUnreadable"), summary && t("work.lastReadBelow"), failure].filter(Boolean).join(" ")} <GhLoginButton failure={failure} onRetry={refresh} />
        </div>
      )}
      {summary && (
        <div className="work-scroll" {...scroll}>
          {/* 다른 사람이 기다리는 일이다. 내 PR 이 많아도 보이게 먼저 둔다. */}
          {requests.length > 0 && requestSection}
          <section className="work-section">
            <h3>{t("work.myPulls", { count: `${summary.myPullRequests.length}${summary.morePullRequests !== undefined ? "+" : ""}` })}</h3>
            {summary.myPullRequests.length === 0 && <p className="muted">{t("work.noOpenPulls")}</p>}
            {groupByRepository(summary.myPullRequests, currentRepository ?? null).map(([repository, pulls]) => <div key={repository} data-testid="github-repository-group">
              <h4>{repository} ({pulls.length})</h4>
              <ul>
                {pulls.map((pull) => <PullRequestRow key={pull.url} pull={pull} github={github} grouped onHandOff={onHandOff} />)}
              </ul>
            </div>)}
            {summary.morePullRequests !== undefined && <p className="muted">{t("work.olderPulls", { count: summary.morePullRequests })}</p>}
          </section>
          {requests.length === 0 && requestSection}
        </div>
      )}
    </aside>
  );
}
