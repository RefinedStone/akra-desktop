export type DesktopAgentTheme = "light" | "dark";

export type DesktopAgentProposal =
  | { kind: "theme"; theme: DesktopAgentTheme }
  | { kind: "thread"; threadId: string };

export type DesktopAgentRequest =
  | { method: "screen/read" | "panel/open" | "theme/read" }
  | { method: "action/prepare"; preparationId: string; expiresAt: number; proposal: DesktopAgentProposal }
  | { method: "action/apply"; preparationId: string };

export type DesktopAgentAction = DesktopAgentRequest & {
  id: string;
  scope: string;
  deadline: number;
};

export type DesktopAgentView = "home" | "thread" | "fleet";

export type DesktopAgentGuard = "needs_user" | "user_editing" | "stale" | "timeout" | "busy";

export type DesktopAgentAnswer =
  | { status: "done"; view: DesktopAgentView; reviewAvailable: boolean; reviewOpen: boolean }
  | { status: DesktopAgentGuard }
  | { status: "theme"; theme: DesktopAgentTheme }
  | { status: "prepared"; current: string; requested: string }
  | { status: "applied" };
