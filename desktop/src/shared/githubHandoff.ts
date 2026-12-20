export interface GitHubHandoffPage<T> {
  readonly items: readonly T[];
  readonly truncated: boolean;
}

export interface GitHubFailedCheck {
  readonly id: number;
  readonly name: string;
  readonly url: string;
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
