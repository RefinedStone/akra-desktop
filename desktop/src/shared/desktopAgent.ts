import type { GitDiffSide } from "./gitDiffContext";

export type DesktopAgentTheme = "light" | "dark";

export type DesktopAgentProposal =
  | { kind: "theme"; theme: DesktopAgentTheme }
  | { kind: "thread"; threadId: string };

export type DesktopAgentRequest =
  | { method: "screen/read" | "panel/open" | "theme/read" }
  | { method: "action/prepare"; preparationId: string; expiresAt: number; proposal: DesktopAgentProposal }
  | { method: "action/apply"; preparationId: string }
  | DesktopAgentReviewRequest;

export type DesktopAgentReviewRequest =
  | { method: "review/read" }
  | { method: "review/navigate"; targetId: string; navigation: DesktopAgentReviewNavigation };

export type DesktopAgentReviewNavigation =
  | { kind: "select" | "open" }
  | { kind: "line"; side: GitDiffSide; line: number };

export interface DesktopAgentReviewItem {
  item_id: string;
  line: number | null;
  status: "closed" | "open" | "selected";
}

export const MAX_DESKTOP_AGENT_REVIEW_ITEMS = 128;

export type DesktopAgentAction = DesktopAgentRequest & {
  id: string;
  scope: string;
  deadline: number;
};

export type DesktopAgentView = "home" | "thread" | "fleet";

export type DesktopAgentGuard = "needs_user" | "user_editing" | "stale" | "timeout" | "busy" | "denied";

export type DesktopAgentAnswer =
  | { status: "done"; view: DesktopAgentView; reviewAvailable: boolean; reviewOpen: boolean }
  | { status: DesktopAgentGuard }
  | { status: "theme"; theme: DesktopAgentTheme }
  | { status: "prepared"; current: string; requested: string }
  | { status: "applied" }
  | { status: "review"; items: DesktopAgentReviewItem[] }
  | { status: "review_item"; item: DesktopAgentReviewItem };
