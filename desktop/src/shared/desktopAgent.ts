export type DesktopAgentAction = {
  id: string;
  scope: string;
  deadline: number;
  method: "screen/read" | "panel/open";
};

export type DesktopAgentView = "home" | "thread" | "fleet";

export type DesktopAgentAnswer =
  | { status: "done"; view: DesktopAgentView; reviewAvailable: boolean; reviewOpen: boolean }
  | { status: "needs_user" | "user_editing" | "stale" | "timeout" | "busy" };
