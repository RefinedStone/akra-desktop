// GitHub 업무 패널이다 (R4). 저장소별로 묶은 내 PR(CI, 해결 안 된 리뷰)과 나에게 온 리뷰 요청을 보여 준다. 열 때와 "새로 고침" 때만 읽고, 읽는 동안 앞의 목록을 둔다.
// "스레드로 넘기기" 는 충돌, 실패한 CI 검사, 해결되지 않은 리뷰 코멘트, 마지막 커밋 뒤의 글로 새 스레드를 만들고 입력창만 채운다. 보내기는 사용자가 한다.
import { useEffect, useState } from "react";

import type { GitHubBridge, GitHubPullRequest, GitHubSummary } from "../../shared/bridge";
import { relativeAge } from "../sidebar/threadStatus";
import { groupByRepository } from "./githubProjects";
import { useAction } from "./useAction";

/** 마지막으로 읽은 목록이다. 읽는 데 몇 초가 걸리므로, 패널을 다시 열면 이것부터 보인다. */
let lastSummary: GitHubSummary | null = null;
/** 패널을 닫아도 읽기는 끝난다. 먼저 시작해서 늦게 끝난 읽기가 새 목록을 덮지 않게 한다. */
let startedReads = 0, shownRead = 0;

const CHECK_LABEL: Record<string, string> = { SUCCESS: "CI 통과", FAILURE: "CI 실패", ERROR: "CI 오류", PENDING: "CI 진행 중", EXPECTED: "CI 대기" };

function PullRequestRow({
  pull,
  github,
  grouped = false,
  onHandOff,
}: {
  pull: GitHubPullRequest;
  /** 저장소 이름이 묶음의 제목에 있다. */
  grouped?: boolean;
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
          {pull.updatedAt && <span title={`마지막 변경 ${new Date(pull.updatedAt).toLocaleString()}`}> · {relativeAge(Date.parse(pull.updatedAt) / 1000, Date.now())}</span>}
        </span>
        {pull.isDraft && <span className="work-badge">초안</span>}
        {pull.conflict && <span className="work-badge checks-failure" title="대상 브랜치와 충돌합니다. 고칠 때까지 GitHub 가 검사를 시작하지 않습니다">충돌</span>}
        {pull.checks && <span className={`work-badge checks-${pull.checks.toLowerCase()}`}>{CHECK_LABEL[pull.checks] ?? pull.checks}</span>}
        {pull.unresolvedThreads !== null && pull.unresolvedThreads > 0 && (
          <span className="work-badge" data-testid="github-unresolved">
            리뷰 {pull.unresolvedThreads}건
          </span>
        )}
        {pull.newComments > 0 && (
          <span className="work-badge" title="마지막 커밋 뒤에 사람이 쓴 리뷰와 댓글입니다" data-testid="github-new-comments">
            새 댓글 {pull.newComments}건
          </span>
        )}
        {onHandOff && needsWork && (
          <button type="button" onClick={() => void handOff()} disabled={busy} data-testid="github-hand-off">
            {busy ? "읽는 중…" : "스레드로 넘기기"}
          </button>
        )}
      </div>
      {error && <div className="error">{error}</div>}
    </li>
  );
}

export function GitHubPanel({ github, onHandOff, currentRepository, onCreate }: {
  github: GitHubBridge;
  onHandOff(pull: GitHubPullRequest): Promise<void>;
  currentRepository?: string | null;
  onCreate?(): Promise<void>;
}) {
  const createAction = useAction();
  const [summary, setSummary] = useState(lastSummary);
  const [failure, setFailure] = useState<string | null>(null);
  const [reading, setReading] = useState(true);

  const refresh = () => {
    setReading(true);
    const read = ++startedReads;
    github.summary().then(
      (result) => {
        if (read > shownRead) { shownRead = read; lastSummary = result; }
        setSummary(lastSummary);
        setFailure(null);
      },
      (error: unknown) => setFailure(error instanceof Error ? error.message : String(error)),
    ).finally(() => setReading(false));
  };
  useEffect(refresh, [github]);

  const requests = summary?.reviewRequests ?? [];
  const requestSection = (
    <section className="work-section">
      <h3>리뷰 요청 ({requests.length})</h3>
      {requests.length === 0 && <p className="muted">받은 리뷰 요청이 없습니다.</p>}
      <ul>
        {requests.map((pull) => (
          <PullRequestRow key={pull.url} pull={pull} github={github} />
        ))}
      </ul>
    </section>
  );

  return (
    <aside className="work-panel" data-testid="github-panel">
      <div className="work-header">
        <strong>GitHub</strong>
        {onCreate && <button type="button" disabled={!currentRepository || createAction.busy}
          title={currentRepository ? currentRepository + "에 새 이슈 작성" : "저장소의 작업 폴더를 먼저 선택하세요"}
          onClick={() => void createAction.run(onCreate)} data-testid="github-create-issue">새 이슈</button>}
        {summary && <span className="muted">{summary.login}</span>}
        <button type="button" onClick={refresh} disabled={reading}>
          {reading ? "읽는 중…" : "새로 고침"}
        </button>
      </div>
      {createAction.error && <div className="error work-section">{createAction.error}</div>}
      {failure !== null && (
        <div className="error work-section" data-testid="github-error">
          GitHub 정보를 읽을 수 없습니다. gh 설치와 `gh auth login` 을 확인하세요. {summary && "아래는 마지막으로 읽은 목록입니다. "}{failure}
        </div>
      )}
      {summary && (
        <div className="work-scroll">
          {/* 다른 사람이 기다리는 일이다. 내 PR 이 많아도 보이게 먼저 둔다. */}
          {requests.length > 0 && requestSection}
          <section className="work-section">
            <h3>내 PR ({summary.myPullRequests.length}{summary.morePullRequests !== undefined && "+"})</h3>
            {summary.myPullRequests.length === 0 && <p className="muted">열린 PR 이 없습니다.</p>}
            {groupByRepository(summary.myPullRequests, currentRepository ?? null).map(([repository, pulls]) => <div key={repository} data-testid="github-repository-group">
              <h4>{repository} ({pulls.length})</h4>
              <ul>
                {pulls.map((pull) => <PullRequestRow key={pull.url} pull={pull} github={github} grouped onHandOff={onHandOff} />)}
              </ul>
            </div>)}
            {summary.morePullRequests !== undefined && <p className="muted">오래된 PR {summary.morePullRequests}개는 읽지 않았습니다. GitHub 에서 확인하세요.</p>}
          </section>
          {requests.length === 0 && requestSection}
        </div>
      )}
    </aside>
  );
}
