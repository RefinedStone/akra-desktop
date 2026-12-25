import { useLayoutEffect, useRef, useState } from "react";

import type { GitHubFailedCheck, GitHubHandoffBridge, GitHubHandoffPage, GitHubReviewComment } from "../../shared/githubHandoff";
import { useDesktopStore } from "../session/desktopStore";
import { setDraft, toast, useUiStore } from "../session/uiStore";
import { Markdown } from "./Markdown";
import { appendDraftQuote } from "./quote";
import { threadDraftKey } from "./threadDraftKey";

type Kind = "checks" | "reviews";
type State =
  | { readonly status: "loading" | "failed"; readonly kind: Kind }
  | { readonly status: "ready"; readonly kind: "checks"; readonly page: GitHubHandoffPage<GitHubFailedCheck> }
  | { readonly status: "ready"; readonly kind: "reviews"; readonly page: GitHubHandoffPage<GitHubReviewComment> };

export function GitHubHandoff({ github, prUrl, headOid, threadId, cwd, navigationRevision, showChecks }: {
  readonly github: GitHubHandoffBridge;
  readonly prUrl: string;
  readonly headOid: string;
  readonly threadId: string;
  readonly cwd: string;
  readonly navigationRevision: number;
  readonly showChecks: boolean;
}) {
  const [state, setState] = useState<State | null>(null);
  const [excerpt, setExcerpt] = useState<"idle" | "loading" | "failed">("idle");
  const request = useRef(0);
  useLayoutEffect(() => () => { request.current++; }, []);

  const current = (id: number) => {
    const ui = useUiStore.getState();
    const desktop = useDesktopStore.getState();
    return request.current === id && ui.view === "thread" && ui.panel === "review" &&
      ui.navigationRevision === navigationRevision && desktop.openThreadId === threadId &&
      desktop.transcript?.threadId === threadId && desktop.transcript?.cwd === cwd;
  };

  const append = (id: number, text: string) => {
    if (!current(id)) return;
    const key = threadDraftKey(threadId);
    const draft = useUiStore.getState().drafts[key] ?? "";
    setDraft(key, appendDraftQuote(draft, text));
    setExcerpt("idle");
    setState(null);
    toast("입력 초안에 추가했습니다.");
    requestAnimationFrame(() => {
      if (current(id)) document.querySelector<HTMLTextAreaElement>('[data-testid="composer-input"]')?.focus();
    });
  };

  const open = async (kind: Kind) => {
    const id = ++request.current;
    if (!current(id)) return;
    setExcerpt("idle");
    if (state?.kind === kind && state.status !== "failed") {
      setState(null);
      return;
    }
    setState({ status: "loading", kind });
    try {
      if (kind === "checks") {
        const page = await github.failedChecks(prUrl, headOid);
        if (current(id)) setState({ status: "ready", kind, page });
      } else {
        const page = await github.reviewComments(prUrl, headOid);
        if (current(id)) setState({ status: "ready", kind, page });
      }
    } catch {
      if (current(id)) setState({ status: "failed", kind });
    }
  };

  const insertCheck = async (checkId: number) => {
    const id = ++request.current;
    if (!current(id)) return;
    setExcerpt("loading");
    try {
      const log = await github.checkExcerpt(prUrl, headOid, checkId);
      append(id, ["CI 실패 · " + log.name, log.url, "", log.text].join("\n"));
    } catch {
      if (current(id)) setExcerpt("failed");
    }
  };

  const insertReview = (comment: GitHubReviewComment) => {
    const heading = ["PR 리뷰", comment.author, comment.location].filter(Boolean).join(" · ");
    append(++request.current, [heading, comment.url, "", comment.text].join("\n"));
  };

  return (
    <div className="work-section" data-testid="github-handoff">
      <div className="offer-buttons">
        {showChecks && <button type="button" className="button" aria-expanded={state?.kind === "checks"}
          onClick={() => void open("checks")}>실패 기록 넘기기</button>}
        <button type="button" className="button" aria-expanded={state?.kind === "reviews"}
          onClick={() => void open("reviews")}>PR 리뷰 댓글 넘기기</button>
      </div>
      {state?.status === "loading" && <p className="muted" role="status">GitHub 자료를 읽는 중…</p>}
      {state?.status === "failed" && <p className="error" role="alert">목록을 읽지 못했습니다. PR 상태를 새로 고친 뒤 다시 시도하세요.</p>}
      {state?.status === "ready" && (
        <>
          {state.page.items.length === 0 && <p className="muted">
            {state.kind === "checks" ? "읽을 수 있는 GitHub Actions 실패 기록이 없습니다." : "넘길 PR 리뷰 댓글이 없습니다."}
          </p>}
          {!!state.page.resolved && <p className="muted">해결한 의견 {state.page.resolved}개는 뺐습니다.</p>}
          {state.page.truncated && <p className="muted">목록의 일부입니다. 나머지는 GitHub에서 확인하세요.</p>}
          {state.kind === "checks" && <ul>
            {state.page.items.map(check => <li key={check.id} className="work-item">
              <button type="button" className="work-link" disabled={excerpt === "loading"}
                onClick={() => void insertCheck(check.id)}>{check.name}</button>
            </li>)}
          </ul>}
          {state.kind === "reviews" && <ul>
            {state.page.items.map(comment => <li key={comment.url} className="work-item">
              <div>{[comment.author, comment.location].filter(Boolean).join(" · ")}</div>
              <div className="handoff-text"><Markdown text={comment.text} images={false} internalLinks={false} skipHtml /></div>
              <button type="button" className="button" onClick={() => insertReview(comment)}>이 댓글을 초안에 추가</button>
            </li>)}
          </ul>}
        </>
      )}
      {excerpt === "loading" && <p className="muted" role="status">실패 로그를 읽는 중…</p>}
      {excerpt === "failed" && <p className="error" role="alert">실패 로그를 읽지 못했습니다. PR 상태를 새로 고친 뒤 다시 시도하세요.</p>}
    </div>
  );
}
