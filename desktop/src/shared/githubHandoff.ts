export interface GitHubHandoffPage<T> {
  readonly items: readonly T[];
  readonly truncated: boolean;
  /** 해결해서 뺀 리뷰 스레드의 수이다. */
  readonly resolved?: number;
}

export interface GitHubFailedCheck {
  readonly id: number;
  readonly name: string;
  readonly url: string;
  /** 실패한 것이 아니라 멈춘 작업이다. */
  readonly cancelled?: boolean;
}

export interface GitHubCheckExcerpt extends GitHubFailedCheck {
  readonly text: string;
}

export interface GitHubReviewComment {
  readonly url: string;
  readonly author: string;
  readonly location: string | null;
  readonly text: string;
}

export interface GitHubHandoffBridge {
  failedChecks(prUrl: string, headOid: string): Promise<GitHubHandoffPage<GitHubFailedCheck>>;
  checkExcerpt(prUrl: string, headOid: string, checkId: number): Promise<GitHubCheckExcerpt>;
  reviewComments(prUrl: string, headOid: string): Promise<GitHubHandoffPage<GitHubReviewComment>>;
}
