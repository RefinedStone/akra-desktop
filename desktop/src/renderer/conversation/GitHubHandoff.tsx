import { useLayoutEffect, useRef, useState } from "react";

import type { GitHubFailedCheck, GitHubHandoffBridge, GitHubHandoffPage, GitHubReviewComment } from "../../shared/githubHandoff";
import { t } from "../../shared/i18n";
import { localStoreOf, showsLocalConversation } from "../session/localConversation";
import { toast, useUiStore } from "../session/uiStore";
import { addToDraft } from "./addToDraft";
import { Markdown } from "./Markdown";
import { appendDraftQuote } from "./quote";

type Kind = "checks" | "reviews";
type State =
  | { readonly status: "loading" | "failed"; readonly kind: Kind }
  | { readonly status: "ready"; readonly kind: "checks"; readonly page: GitHubHandoffPage<GitHubFailedCheck> }
  | { readonly status: "ready"; readonly kind: "reviews"; readonly page: GitHubHandoffPage<GitHubReviewComment> };

const reviewQuote = (comment: GitHubReviewComment): string =>
  [[t("conversation.prReview"), comment.author, comment.location].filter(Boolean).join(" · "), comment.url, "", comment.text].join("\n");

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
  /** 이미 초안에 넣은 댓글의 주소이다. 목록을 다시 열면 비운다. */
  const [added, setAdded] = useState<ReadonlySet<string>>(new Set());
  const request = useRef(0);
  useLayoutEffect(() => () => { request.current++; }, []);

  const current = (id: number) => {
    const ui = useUiStore.getState();
    const desktop = localStoreOf(ui).getState();
    return request.current === id && showsLocalConversation(ui) && ui.panel === "review" &&
      ui.navigationRevision === navigationRevision && desktop.openThreadId === threadId &&
      desktop.transcript?.threadId === threadId && desktop.transcript?.cwd === cwd;
  };

  const append = (id: number, texts: readonly string[]): boolean => {
    if (!current(id)) return false;
    addToDraft((draft) => texts.reduce((all, text) => appendDraftQuote(all, text), draft), "", () => current(id));
    setExcerpt("idle");
    toast(texts.length > 1 ? t("conversation.commentsInDraft", { count: texts.length }) : t("conversation.addedToDraft"));
    return true;
  };

  const open = async (kind: Kind) => {
    const id = ++request.current;
    if (!current(id)) return;
    setExcerpt("idle");
    setAdded(new Set());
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
      if (append(id, [[`${t("conversation.ciFailed")} · ` + log.name, log.url, "", log.text].join("\n")])) setState(null);
    } catch {
      if (current(id)) setExcerpt("failed");
    }
  };

  const reviews = state?.status === "ready" && state.kind === "reviews" ? state.page.items.filter(({ url }) => !added.has(url)) : [];
  const inCode = reviews.filter(({ location }) => location !== null);
  // 하나씩 고를 수 있게, 넣지 않은 댓글이 있으면 목록을 열어 둔다.
  const insertReviews = (comments: readonly GitHubReviewComment[]) => {
    if (!append(++request.current, comments.map(reviewQuote))) return;
    setAdded(new Set([...added, ...comments.map(({ url }) => url)]));
    if (comments.length === reviews.length) setState(null);
  };

  return (
    <div className="work-section" data-testid="github-handoff">
      <div className="offer-buttons">
        {showChecks && <button type="button" className="button" aria-expanded={state?.kind === "checks"}
          onClick={() => void open("checks")}>{t("conversation.handFailure")}</button>}
        <button type="button" className="button" aria-expanded={state?.kind === "reviews"}
          onClick={() => void open("reviews")}>{t("conversation.handReview")}</button>
      </div>
      {state?.status === "loading" && <p className="muted" role="status">{t("conversation.readingGithub")}</p>}
      {state?.status === "failed" && <p className="error" role="alert">{t("conversation.listUnreadable")}</p>}
      {state?.status === "ready" && (
        <>
          {state.page.items.length === 0 && <p className="muted">
            {state.kind === "checks" ? t("conversation.noFailures") : t("conversation.noReviewComments")}
          </p>}
          {!!state.page.resolved && <p className="muted">{t("conversation.resolvedLeftOut", { count: state.page.resolved })}</p>}
          {state.page.truncated && <p className="muted">{t("conversation.listPart")}</p>}
          {state.kind === "checks" && <ul>
            {state.page.items.map(check => <li key={check.id} className="work-item">
              <button type="button" className="work-link" disabled={excerpt === "loading"}
                onClick={() => void insertCheck(check.id)}>{check.name}</button>{check.cancelled && <span className="muted"> {t("common.cancelled")}</span>}
            </li>)}
          </ul>}
          {inCode.length > 1 && <button type="button" className="button" onClick={() => insertReviews(inCode)}>{t("conversation.addAllInCode", { count: inCode.length })}</button>}
          {state.kind === "reviews" && <ul>
            {state.page.items.map(comment => <li key={comment.url} className="work-item">
              <div>{[comment.author, comment.location].filter(Boolean).join(" · ")}</div>
              <div className="handoff-text"><Markdown text={comment.text} images={false} internalLinks={false} tagless /></div>
              <button type="button" className="button" disabled={added.has(comment.url)} onClick={() => insertReviews([comment])}>{added.has(comment.url) ? t("conversation.inDraft") : t("conversation.addThisComment")}</button>
            </li>)}
          </ul>}
        </>
      )}
      {excerpt === "loading" && <p className="muted" role="status">{t("conversation.readingLog")}</p>}
      {excerpt === "failed" && <p className="error" role="alert">{t("conversation.logUnreadable")}</p>}
    </div>
  );
}
