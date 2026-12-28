// 브랜치가 기준 브랜치 뒤에 더한 커밋과 그 브랜치의 PR 이다 (R10). `변경` 패널의 작업 트리 목록 아래에 있다.
// 커밋의 변경은 펼칠 때 하나씩 읽는다.
import { type ReactNode, useMemo, useState } from "react";
import { create } from "zustand";

import type { AkraBridge, GitActionResult, GitBranchSummary, GitChecksState, GitCommit, GitPublishResult, GitPullRequest } from "../../shared/bridge";
import { Icon } from "../design/icons";
import { ProtectedPush } from "../git/ProtectedPush";
import { toast } from "../session/uiStore";
import { noteUnsavedText } from "../session/unsavedEdits";
import { relativeAge } from "../sidebar/threadStatus";
import { GhLoginButton } from "../work/GhLoginButton";
import { addToDraft } from "./addToDraft";
import { canCreatePullRequest, canPush, initialPullRequestDraft, type LoadedSummary } from "./branchPublish";
import { type DiffFile, parseGitDiff } from "./diff";
import { DiffFileList } from "./DiffView";
import { GitFailure } from "./GitFailure";
import { appendText } from "./quote";

export type BranchState = { phase: "idle" } | { phase: "loading" } | { phase: "loaded"; summary: GitBranchSummary } | { phase: "failed"; message: string };

type CommitReader = Pick<AkraBridge, "gitCommitDiff" | "gitCommitPictures">;

/** 커밋의 파일 하나를 그림으로 읽는다. 더한 파일에는 앞이, 지운 파일에는 뒤가 없다. */
export const commitPictures = (git: Pick<AkraBridge, "gitCommitPictures">, cwd: string, sha: string) => (file: DiffFile) =>
  git.gitCommitPictures(cwd, sha, file.kind === "add" ? null : file.path, file.kind === "delete" ? null : file.movePath ?? file.path);
type Publisher = Pick<AkraBridge, "gitPush" | "gitFetch" | "gitFastForward" | "gitCreatePullRequest" | "gitOperator">;

/** 몇 분 걸릴 수 있는 일이다. 화면의 이름은 아래의 표에 있다. */
type PublishAction = "fetch" | "receive" | "push" | "pullRequest";
const ACTION_NAMES: Record<PublishAction, string> = { fetch: "가져오기", receive: "받기", push: "push", pullRequest: "PR 만들기" };
export type RunningAction = PublishAction | "goBack";

/** 동작 하나가 끝날 때까지 패널의 모든 동작 버튼을 막는다. */
export interface ActionLock {
  busy: boolean;
  /** 하고 있는 일이다. 그 단추가 하는 중이라고 말한다. */
  running?: RunningAction | "other";
  setBusy(busy: boolean, running?: RunningAction): void;
}

interface PullRequestForm { title: string; body: string; base: string; draft: boolean }
/** 폴더와 브랜치마다 쓰던 PR 글이다. 다른 탭이나 대화에 다녀와도 남는다. 앱을 끄면 사라지므로, 사람이 고친 글(`edited`)이 있으면 끄기 전에 묻는다. */
const usePullRequestForms = create<Readonly<Record<string, { form: PullRequestForm; edited: boolean } | null>>>(() => ({}));
usePullRequestForms.subscribe((all) => noteUnsavedText("pullRequest", Object.values(all).some((each) => each?.edited)));

interface PublishFailure { readonly action: PublishAction; readonly text: string; /** 그때의 커밋이다. 새 커밋을 만들면 지난 까닭이다. */ readonly headOid: string | null }
/** 폴더와 브랜치마다 마지막으로 실패한 까닭이다. push 는 몇 분 걸려서 패널을 닫은 뒤에 실패할 수 있다. */
const usePublishFailures = create<Readonly<Record<string, PublishFailure | null>>>(() => ({}));
const branchKey = (cwd: string, { branch }: LoadedSummary) => `${cwd}\n${branch}`;
const reportFailure = (cwd: string, summary: LoadedSummary, action: PublishAction, text: string) => {
  usePublishFailures.setState({ [branchKey(cwd, summary)]: { action, text, headOid: summary.headOid ?? null } });
  toast(`${ACTION_NAMES[action]} 실패${text.length > 200 || text.includes("\n") ? ` · 까닭은 변경 패널에 있습니다` : `: ${text}`}`);
};
const errorText = (error: unknown) => error instanceof Error ? error.message : String(error);

/** 원격 브랜치에 이 브랜치에 없는 커밋이 있을 때, 그 수와 다음에 할 일이다. */
function RemoteAheadLine({ cwd, summary, git, lock, onChanged }: { cwd: string; summary: LoadedSummary; git: Publisher; lock: ActionLock; onChanged(): void }) {
  const { branch, remoteBranch, remoteAhead: ahead } = summary;
  if (!ahead) return null;
  const run = (name: PublishAction, action: Promise<GitActionResult>) => {
    lock.setBusy(true, name);
    usePublishFailures.setState({ [branchKey(cwd, summary)]: null });
    action
      .then((result) => { if (!result.ok) reportFailure(cwd, summary, name, result.message); }, (error: unknown) => reportFailure(cwd, summary, name, errorText(error)))
      .finally(() => { lock.setBusy(false); onChanged(); });
  };
  return (
    <div className="remote-ahead" role="status" data-testid="remote-ahead">
      {ahead.kind === "unfetched" ? <>
        <span>PR 에 이 PC 에 없는 커밋이 있습니다.</span>
        <button type="button" className="button" disabled={lock.busy} data-delivery-action="receive" onClick={() => run("fetch", git.gitFetch(cwd))}>{lock.running === "fetch" ? "가져오는 중…" : "가져오기"}</button>
      </> : ahead.dropped === ahead.count ? <span>이 브랜치가 버린 커밋 {ahead.count}개가 {remoteBranch} 에 남아 있습니다. 원격에서도 버리려면 아래의 강제 push 를 쓰세요.</span>
      : ahead.dropped > 0 ? <span>{remoteBranch} 에 이 브랜치에 없는 커밋이 {ahead.count}개 있습니다. 그 가운데 {ahead.dropped}개는 이 브랜치가 버린 것입니다. 합치면 되살아나므로 그래프에서 먼저 확인하세요.</span>
      : summary.hasUnpushedCommits === false && branch && summary.headOid ? <>
        <span>{remoteBranch} 에 이 브랜치에 없는 커밋이 {ahead.count}개 있습니다.</span>
        <button type="button" className="button" disabled={lock.busy} data-delivery-action="receive" onClick={() => run("receive", git.gitFastForward(cwd, { branch, headOid: summary.headOid!, tip: ahead.tip }))}>{lock.running === "receive" ? "받는 중…" : "받기"}</button>
      </> : <>
        <span>{remoteBranch} 에 이 브랜치에 없는 커밋이 {ahead.count}개 있습니다. 합친 뒤에 push 할 수 있습니다.</span>
        <button type="button" className="button" onClick={() => addToDraft(appendText, `${cwd} 의 ${branch} 브랜치에 ${remoteBranch} 의 새 커밋 ${ahead.count}개를 합쳐 주세요. 충돌이 나면 고치기 전에 알려 주세요. push 는 하지 마세요.`)}>합치기를 초안에 넣기</button>
      </>}
    </div>
  );
}

/** PR 을 만들기 전에 충돌을 말한다. 열린 PR 이 이미 충돌이면 위의 다음 일이 말한다. */
function BaseConflictLine({ cwd, summary }: { cwd: string; summary: LoadedSummary }) {
  const { branch, base, behind, pullRequest } = summary;
  if (!behind?.conflicts || summary.remoteAhead || (pullRequest?.state === "OPEN" && pullRequest.conflict)) return null;
  const { conflicts } = behind, names = conflicts.slice(0, 3).join(", ") + (conflicts.length > 3 ? ` 외 ${conflicts.length - 3}개` : "");
  const what = conflicts.length > 0 ? `파일 ${conflicts.length}개가 충돌합니다: ${names}` : "충돌합니다";
  return (
    <div className="remote-ahead" role="status" data-testid="base-conflict">
      <span>지금 {base} 와 합치면 {what}</span>
      <button type="button" className="button" onClick={() => addToDraft(appendText, `${cwd} 의 ${branch ?? "지금"} 브랜치를 ${base} 와 합치면 ${what}. 합치고 충돌을 고쳐 주세요. push 는 하지 마세요.`)}>충돌 고치기를 초안에 넣기</button>
    </div>
  );
}

/** push 버튼과 PR 만들기 양식이다. 둘 다 main 이 확인 창을 띄운 뒤에 실행한다. */
function PublishActions({ cwd, summary, git, lock, onChanged, onOpenUrl }: { cwd: string; summary: LoadedSummary; git: Publisher; lock: ActionLock; onChanged(): void; onOpenUrl(url: string): void }) {
  const formKey = branchKey(cwd, summary);
  const failure = usePublishFailures((all) => all[formKey]);
  const { form = null, edited = false } = usePullRequestForms((all) => all[formKey]) ?? {};
  const setForm = (next: PullRequestForm | null, changed = false) => usePullRequestForms.setState({ [formKey]: next && { form: next, edited: changed } });
  const run = (name: PublishAction, action: Promise<GitPublishResult>, done: (url: string | null) => void) => {
    lock.setBusy(true, name);
    usePublishFailures.setState({ [formKey]: null });
    action
      .then(
        (result) => {
          if (result.ok) {
            done(result.url);
            onChanged();
          } else if (result.unconfirmed) {
            toast(`${ACTION_NAMES[name]} 결과 미확인: ${result.message}`);
            onChanged();
          } else if (!result.cancelled) {
            reportFailure(cwd, summary, name, result.message);
            // 거절된 까닭이 저장소에 있을 수 있다: 원격이 앞섰거나 브랜치가 바뀌었다.
            onChanged();
          }
        },
        (error: unknown) => reportFailure(cwd, summary, name, errorText(error)),
      )
      .finally(() => lock.setBusy(false));
  };
  const pushable = canPush(summary);
  const creatable = canCreatePullRequest(summary);
  if (!summary.branch) return null;
  // 원격이 앞서 있으면 위의 줄이 까닭과 다음 일을 말한다.
  const why = failure && failure.headOid === (summary.headOid ?? null) && !(failure.action === "push" && summary.remoteAhead)
    ? <GitFailure cwd={cwd} action={ACTION_NAMES[failure.action]} text={failure.text} /> : null;
  return (
    <div className="publish">
      <div className="publish-buttons">
        {pushable && (
          <button type="button" className="button primary" disabled={lock.busy || summary.remoteAhead !== undefined} onClick={() => run("push", git.gitPush(cwd), () => toast("push 했습니다"))} data-testid="branch-push" data-delivery-action="push">
            {lock.running === "push" ? "push 하는 중…" : "push"}
          </button>
        )}
        {creatable && !form && (
          <button type="button" className="button primary" disabled={lock.busy} onClick={() => setForm({ ...initialPullRequestDraft(summary), draft: false })} data-testid="branch-pr-new" data-delivery-action="pr">
            <Icon name="pullRequest" size={13} />
            PR 만들기
          </button>
        )}
      </div>
      {failure?.action !== "pullRequest" && why}
      <ProtectedPush key={`${cwd}:${summary.branch}`} cwd={cwd} branch={summary.branch} git={git} refresh={onChanged} />
      {/* 그 사이에 다른 곳에서 PR 을 만들었어도 사람이 쓴 글은 보인다. 복사하거나 취소할 수 있다. */}
      {(creatable || edited) && form && (
        <form
          className="work-form publish-form"
          data-testid="branch-pr-form"
          onSubmit={(event) => {
            event.preventDefault();
            run("pullRequest", git.gitCreatePullRequest(cwd, form), (url) => {
              setForm(null);
              toast("PR 을 만들었습니다");
              if (url) onOpenUrl(url);
            });
          }}
        >
          <label>
            제목
            <input value={form.title} onChange={(event) => setForm({ ...form, title: event.target.value }, true)} maxLength={256} required data-delivery-action="pr" />
          </label>
          <label>
            본문
            <textarea value={form.body} onChange={(event) => setForm({ ...form, body: event.target.value }, true)} />
          </label>
          <label>
            대상 브랜치
            <input value={form.base} onChange={(event) => setForm({ ...form, base: event.target.value }, true)} required />
          </label>
          <label className="publish-check">
            <input type="checkbox" checked={form.draft} onChange={(event) => setForm({ ...form, draft: event.target.checked }, true)} />
            초안으로 만들기
          </label>
          {failure?.action === "pullRequest" && why}
          {!creatable && <p className="muted">지금은 이 브랜치로 PR 을 만들 수 없습니다. 쓴 글이 필요하면 복사하고, 필요 없으면 취소하세요.</p>}
          <div className="publish-buttons">
            <button type="submit" className="button primary" disabled={!creatable || lock.busy || form.title.trim().length === 0 || form.base.trim().length === 0}>
              {lock.running === "pullRequest" ? "PR 만드는 중…" : "PR 만들기"}
            </button>
            <button type="button" className="button" onClick={() => setForm(null)}>
              취소
            </button>
          </div>
        </form>
      )}
    </div>
  );
}

type CommitState = { phase: "loading" } | { phase: "loaded"; text: string; truncated: boolean } | { phase: "failed"; message: string };

const PR_STATE_LABEL: Record<GitPullRequest["state"], string> = { OPEN: "열림", MERGED: "병합됨", CLOSED: "닫힘" };
const CHECKS_LABEL: Record<GitChecksState, string> = { SUCCESS: "CI 통과", FAILURE: "CI 실패", PENDING: "CI 진행 중" };
const CHECKS_BADGE: Record<GitChecksState, string> = { SUCCESS: "badge-ok", FAILURE: "badge-bad", PENDING: "badge-warn" };

/** 위 막대와 패널이 함께 쓰는 PR 표시이다. 충돌과 실패한 CI 는 빨간색이다. */
export function pullRequestBadgeClass(pullRequest: GitPullRequest): string {
  return pullRequest.checks === "FAILURE" || (pullRequest.state === "OPEN" && pullRequest.conflict) ? "badge badge-bad" : pullRequest.state === "OPEN" ? "badge badge-ok" : "badge";
}

function PullRequestLine({ pullRequest, onOpenUrl }: { pullRequest: GitPullRequest; onOpenUrl(url: string): void }) {
  return (
    <div className="branch-pr" data-testid="branch-pr">
      <Icon name="pullRequest" size={14} />
      <span className={pullRequestBadgeClass(pullRequest)}>PR #{pullRequest.number}</span>
      <span className="badge">{pullRequest.isDraft && pullRequest.state === "OPEN" ? "초안" : PR_STATE_LABEL[pullRequest.state]}</span>
      {pullRequest.state === "OPEN" && pullRequest.conflict && <span className="badge badge-bad" title={`${pullRequest.baseBranch} 와 충돌합니다. 고칠 때까지 GitHub 가 검사를 시작하지 않습니다`}>충돌</span>}
      {pullRequest.checks && <span className={`badge ${CHECKS_BADGE[pullRequest.checks]}`}>{CHECKS_LABEL[pullRequest.checks]}</span>}
      <span className="bar-spacer" />
      <button type="button" className="button" onClick={() => onOpenUrl(pullRequest.url)}>
        GitHub 에서 열기
      </button>
      <span className="branch-pr-title">{pullRequest.title}</span>
    </div>
  );
}

/** 커밋 한 줄이다. 펼칠 때 변경을 읽는다. `meta` 는 줄의 끝에 쓰는 글이다. */
export function CommitRow({ cwd, commit, git, meta }: { cwd: string; commit: Pick<GitCommit, "sha" | "shortSha" | "subject">; git: CommitReader; meta: ReactNode }) {
  const [open, setOpen] = useState(false);
  const [state, setState] = useState<CommitState>({ phase: "loading" });
  const files = useMemo(() => (state.phase === "loaded" ? parseGitDiff(state.text) : []), [state]);

  const toggle = (next: boolean) => {
    setOpen(next);
    if (next && state.phase !== "loaded") {
      setState({ phase: "loading" });
      git.gitCommitDiff(cwd, commit.sha).then(
        (diff) => setState({ phase: "loaded", ...diff }),
        (error: unknown) => setState({ phase: "failed", message: error instanceof Error ? error.message : String(error) }),
      );
    }
  };

  return (
    <details className="diff-file" data-testid="branch-commit" open={open} onToggle={(event) => toggle(event.currentTarget.open)}>
      <summary>
        <code>{commit.shortSha}</code>
        <span className="commit-subject" title={commit.subject}>{commit.subject}</span>
        {meta}
      </summary>
      {open && state.phase === "loading" && <div className="muted diff-hint">읽는 중…</div>}
      {open && state.phase === "failed" && <div className="error diff-hint">{state.message}</div>}
      {open && state.phase === "loaded" && (
        <div className="commit-files">
          {files.length > 0 ? <DiffFileList files={files} pictures={commitPictures(git, cwd, commit.sha)} /> : <div className="muted diff-hint">줄 단위 변경이 없습니다.</div>}
          {state.truncated && <div className="muted diff-hint">변경이 커서 앞부분만 보여 줍니다.</div>}
        </div>
      )}
    </details>
  );
}

export function BranchCommits({
  cwd,
  state,
  git,
  lock,
  onChanged,
  onOpenUrl,
}: {
  cwd: string;
  state: BranchState;
  git: CommitReader & Publisher;
  lock: ActionLock;
  /** push 나 PR 만들기가 끝났다. 목록을 다시 읽는다. */
  onChanged(): void;
  onOpenUrl(url: string): void;
}) {
  if (state.phase === "idle") {
    return null;
  }
  if (state.phase === "loading") {
    return <div className="muted diff-hint branch-commits">커밋과 PR 을 읽는 중…</div>;
  }
  const failure = state.phase === "failed" ? state.message : state.summary.ok ? null : state.summary.message;
  if (state.phase === "failed" || !state.summary.ok) {
    return (
      <div className="error diff-hint branch-commits" data-testid="branch-error">
        브랜치의 커밋을 읽을 수 없습니다. {failure}
      </div>
    );
  }
  const { summary } = state;
  const unpushed = summary.commits.filter((commit) => commit.pushed === false).length;
  return (
    <section className="branch-commits" data-testid="branch-commits">
      <header className="review-toolbar">
        <strong>커밋 {summary.commits.length}개{summary.truncated && " 이상"}</strong>
        {summary.base ? <span className="muted" title={summary.behind && `마지막으로 가져온 ${summary.base} 에 이 브랜치에 없는 커밋이 ${summary.behind.count}개 있습니다.`} data-testid="branch-base">기준 {summary.base}{summary.behind && ` 에 새 커밋 ${summary.behind.count}개`}</span> : <span className="muted">기준 브랜치를 찾지 못했습니다.</span>}
        {summary.base && unpushed > 0 && <span className="badge badge-warn">push 전 {unpushed}</span>}
        {summary.base && !summary.remoteBranch && summary.branch && summary.pullRequest?.state !== "MERGED" && <span className="muted">원격 브랜치 없음</span>}
      </header>
      {summary.pullRequest ? (
        <>
          <PullRequestLine pullRequest={summary.pullRequest} onOpenUrl={onOpenUrl} />
          {summary.pullRequestError && <div className="muted diff-hint" data-testid="branch-pr-old">PR 을 다시 읽지 못했습니다. 마지막으로 읽은 상태입니다. {summary.pullRequestError} <GhLoginButton failure={summary.pullRequestError} /></div>}
        </>
      ) : (
        <div className="muted diff-hint" data-testid="branch-no-pr">
          {summary.pullRequestError ? `PR 을 읽지 못했습니다. ${summary.pullRequestError}` : summary.repository ? "이 브랜치의 PR 이 없습니다." : "GitHub 저장소가 아니어서 PR 을 찾지 않습니다."} <GhLoginButton failure={summary.pullRequestError} />
        </div>
      )}
      <RemoteAheadLine cwd={cwd} summary={summary} git={git} lock={lock} onChanged={onChanged} />
      <BaseConflictLine cwd={cwd} summary={summary} />
      <PublishActions cwd={cwd} summary={summary} git={git} lock={lock} onChanged={onChanged} onOpenUrl={onOpenUrl} />
      {summary.commits.length > 0 && (
        <div className="working-tree-files diff-file-list">
          {summary.commits.map((commit) => (
            <CommitRow key={commit.sha} cwd={cwd} commit={commit} git={git} meta={<>
              {commit.pushed === false && <span className="badge badge-warn">push 전</span>}
              <span className="muted commit-meta">{commit.author} · {relativeAge(commit.committedAt, Date.now())}</span>
            </>} />
          ))}
        </div>
      )}
    </section>
  );
}
