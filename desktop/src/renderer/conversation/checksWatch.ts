// PR 의 CI 를 기다린다. 사람은 push 한 뒤에 다른 대화로 간다. 그동안에도 읽고, 끝나면 한 번 알린다.
import type { GitBranchSummary, GitPullRequest } from "../../shared/bridge";

/** CI 가 도는 동안 PR 을 다시 읽는 간격이다. */
export const CHECKS_RECHECK_MS = 60_000;
/** 앞의 작업이 끝나야 만드는 작업이 있어서, 잠깐 모두 통과한 것처럼 보인다. 통과는 이만큼 뒤에 한 번 더 읽고 말한다. */
export const CHECKS_CONFIRM_MS = 15_000;
/** 멈춘 CI 를 끝없이 묻지 않는다. */
const GIVE_UP_MS = 2 * 3_600_000;
/** shortcut: 한 번에 이만큼만 본다. 더 많은 PR 을 함께 기다리면 하나의 gh 질문으로 묶는다. */
const MAX_WATCHED = 5;

export const awaitsChecks = (pr: GitPullRequest | null): boolean =>
  pr?.state === "OPEN" && !pr.conflict && !pr.withoutChecks && (pr.checks ?? "PENDING") === "PENDING";

interface Watch<Place> { number: number; root: string; since: number; place: Place; passed: boolean; timer?: number }
/** `root` 는 저장소의 맨 위 폴더이다. */
export interface EndedChecks<Place> { cwd: string; root: string; pr: GitPullRequest; passed: boolean; place: Place }

/** 폴더마다 PR 하나를 본다. `Place` 는 알림을 누르면 갈 곳이다. */
export class ChecksWatch<Place> {
  private readonly watches = new Map<string, Watch<Place>>();
  /** 폴더마다 받은 답의 수이다. */
  private readonly answers = new Map<string, number>();
  private stopped = false;

  constructor(
    /** `fresh` 가 false 이면 잠깐 저장해 둔 PR 을 쓴다. 열린 폴더는 화면도 읽으므로 두 번 묻지 않는다. */
    private readonly read: (cwd: string, fresh: boolean) => Promise<GitBranchSummary>,
    private readonly done: (ended: EndedChecks<Place>) => void,
  ) {}

  /** 화면이 읽은 상태이다. CI 가 돌고 있으면 보기 시작한다. */
  show(cwd: string, summary: GitBranchSummary, place: Place): void {
    this.observe(cwd, summary, place);
  }

  /** 화면이 읽지 않는 폴더를 읽는다. 읽는 동안 다른 답이 왔으면 어느 것이 새것인지 알 수 없으므로 다시 읽는다. */
  async look(cwd: string, place: Place): Promise<void> {
    for (;;) {
      const before = this.answers.get(cwd);
      const summary = await this.read(cwd, true).catch(() => null);
      if (!summary || this.stopped) return;
      if (this.answers.get(cwd) === before) return this.observe(cwd, summary, place);
    }
  }

  stop(): void {
    this.stopped = true;
    for (const cwd of [...this.watches.keys()]) this.forget(cwd);
  }

  private observe(cwd: string, summary: GitBranchSummary, place?: Place): void {
    if (!summary.ok || summary.pullRequestError) return;
    this.answers.set(cwd, (this.answers.get(cwd) ?? 0) + 1);
    const pr = summary.pullRequest;
    const known = this.watches.get(cwd);
    if (known && known.number !== pr?.number) this.forget(cwd);
    const watch = this.watches.get(cwd);
    if (pr && awaitsChecks(pr)) {
      if (watch) {
        this.schedule(cwd, Object.assign(watch, { passed: false, place: place ?? watch.place }));
      } else if (place !== undefined && this.watches.size < MAX_WATCHED) {
        const added = { number: pr.number, root: summary.root ?? cwd, since: Date.now(), place, passed: false };
        this.watches.set(cwd, added);
        this.schedule(cwd, added);
      }
      return;
    }
    if (!pr || !watch) return;
    const mergeable = pr.state === "OPEN" && !pr.conflict;
    const passed = mergeable && pr.checks === "SUCCESS";
    if (passed && (place !== undefined || !watch.passed)) {
      watch.passed = true;
      this.schedule(cwd, watch);
      return;
    }
    this.forget(cwd);
    if (passed || (mergeable && pr.checks === "FAILURE")) this.done({ cwd, root: watch.root, pr, passed, place: watch.place });
  }

  private schedule(cwd: string, watch: Watch<Place>): void {
    window.clearTimeout(watch.timer);
    watch.timer = window.setTimeout(() => void this.check(cwd, watch), watch.passed ? CHECKS_CONFIRM_MS : CHECKS_RECHECK_MS);
  }

  private async check(cwd: string, watch: Watch<Place>): Promise<void> {
    if (Date.now() - watch.since > GIVE_UP_MS) return this.forget(cwd);
    const { timer } = watch;
    // 읽는 동안 화면이 더 새로운 상태를 보였으면 다음 읽기를 이미 정했다. 늦은 답은 버린다.
    const current = () => this.watches.get(cwd) === watch && watch.timer === timer;
    const summary = await this.read(cwd, watch.passed).catch(() => null);
    if (summary && current()) this.observe(cwd, summary);
    if (current()) this.schedule(cwd, watch);
  }

  private forget(cwd: string): void {
    window.clearTimeout(this.watches.get(cwd)?.timer);
    this.watches.delete(cwd);
  }
}
