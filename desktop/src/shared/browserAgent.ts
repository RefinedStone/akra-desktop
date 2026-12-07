import { UI_TOOL_NAMES } from "./agentUi";

export const BROWSER_TOOL_NAMES = [
  "browser_status", "browser_navigate", "browser_back", "browser_forward", "browser_reload",
  "browser_snapshot", "browser_click", "browser_type", "browser_press", "browser_select",
  "browser_scroll", "browser_wait", "browser_screenshot", "browser_console",
  "browser_network_failures", "browser_handoff",
] as const;

export type BrowserToolName = typeof BROWSER_TOOL_NAMES[number];
export type BrowserAutomationTool = Exclude<BrowserToolName, "browser_status" | "browser_handoff">;

export function isBrowserToolName(value: unknown): value is BrowserToolName {
  return BROWSER_TOOL_NAMES.some((name) => name === value);
}

/** 등록 하나가 가지는 도구 묶음이다 (plan 36 §5.1). broker 도 같은 이름을 쓴다. */
export const TOOL_BUNDLES = { browser: BROWSER_TOOL_NAMES, ui: UI_TOOL_NAMES } as const;
export type ToolBundle = keyof typeof TOOL_BUNDLES;
export const isToolBundle = (value: unknown): value is ToolBundle => value === "browser" || value === "ui";
/** 묶음 도구의 MCP 서버 이름이다. 모델은 `mcp__akra_desktop__browser_navigate` 처럼 본다. */
export const AGENT_MCP_SERVER = "akra_desktop";

export type BrowserToolContent =
  | { readonly type: "text"; readonly text: string }
  | { readonly type: "image"; readonly data: string; readonly mimeType: "image/jpeg" };

export interface BrowserToolResult {
  readonly content: readonly BrowserToolContent[];
  readonly isError?: boolean;
}

export interface BrowserRegistration {
  readonly registrationId: string;
  readonly bundles: readonly ToolBundle[];
  readonly sessionFile: string;
  readonly command: string;
  readonly args: readonly string[];
}

/** 다시 연 대화의 등록을 임시로 잡는다. resume 성공 뒤 확정하고, 실패하면 이 claim만 놓는다. */
export interface UiRegistrationClaim extends BrowserRegistration {
  readonly claimId: string;
}

export interface BrowserAgentState {
  readonly phase: "idle" | "active" | "paused" | "handoff" | "unavailable";
  readonly threadId: string | null;
  readonly lastAction: string | null;
  readonly reason: string | null;
  readonly attached: boolean;
}

export interface BrowserAgentBridge {
  /** 묶음을 빼면 `["browser"]` 이다. `browser` 가 있으면 브라우저 패널이 보여야 한다. */
  prepare(bundles?: readonly ToolBundle[]): Promise<BrowserRegistration>;
  bind(registrationId: string, threadId: string): Promise<void>;
  claimUi(threadId: string): Promise<UiRegistrationClaim | null>;
  commitUiClaim(claimId: string): Promise<boolean>;
  releaseUiClaim(claimId: string): Promise<void>;
  release(registrationId: string): Promise<void>;
  setActiveThread(threadId: string | null): Promise<void>;
  pause(): Promise<void>;
  resume(): Promise<void>;
  status(): Promise<BrowserAgentState>;
  onState(listener: (state: BrowserAgentState) => void): () => void;
}
