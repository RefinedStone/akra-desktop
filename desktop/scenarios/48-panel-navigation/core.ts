// plan 48 의 값 층이다 (plan 44 §5.2): 열린 대화 하나와 작업 폴더의 변경이다. 새 core 칸은 없다. 이 파일은 화면 코드(`*.tsx`)를
// 읽지 않는다: node 의 시험도 이 파일을 읽는다.
import { corePanels, lazyCorePanels, type PanelId } from "../../src/renderer/extensions/panelDefinitions";
import type { GatewayAnswer } from "../../src/renderer/scenario/scenarioBridge";
import type { GitStatusResult } from "../../src/shared/bridge";
import type { Thread } from "../../src/shared/protocol/generated/v2/Thread";
import type { Turn } from "../../src/shared/protocol/generated/v2/Turn";

export const WORKSPACE = "/work/shop-web";
export const REPLY = "coupon.ts 의 할인 계산을 cart.ts 와 같은 함수로 옮겼습니다. 시험 12개가 통과했습니다.";
const T0 = Date.UTC(2026, 11, 23, 3, 0, 0) / 1000;

export const ADDED = 24;
export const REMOVED = 8;

/** 지금 제품이 이 상태에서 보이는 패널 열 개이다. 위임, dot 일, 확장은 켠 사람에게만 있다. */
export const TOOLS = [...corePanels.filter(({ id }) => id !== "delegation" && id !== "dot-jobs" && id !== "goal"), ...lazyCorePanels];
export type Tool = typeof TOOLS[number];

/** 메뉴와 레일의 묶음이다. 순서도 이것을 따른다. */
export const GROUPS: readonly { readonly name: string; readonly ids: readonly PanelId[] }[] = [
  { name: "이 저장소", ids: ["review", "graph", "docs"] },
  { name: "할 일", ids: ["kernel", "issues", "work", "saved-views"] },
  { name: "도구", ids: ["browser", "tunnel", "skills"] },
];
export const toolOf = (id: PanelId | null): Tool | undefined => TOOLS.find((tool) => tool.id === id);

/** 단계가 처음에 여는 패널이다. */
export function panelAt(stage: string): PanelId | null {
  if (stage === "closed") return null;
  return stage === "last" ? "skills" : "review";
}

const file = (path: string, added: number, removed: number) => ({ path, originalPath: null, status: " M", untracked: false, directory: false, added, removed });
export const GIT_STATUS: GitStatusResult = {
  ok: true, branch: "fix/cart-total", truncated: false, files: [file("src/cart.ts", 10, 6), file("src/coupon.ts", 14, 2)],
};

const TURN: Turn = {
  id: "turn_1", rootTurnId: null, itemsView: "full", status: "completed", error: null,
  startedAt: T0 - 300, completedAt: T0 - 240, durationMs: 60_000,
  items: [
    { type: "userMessage", id: "item_u", clientId: null, content: [{ type: "text", text: "겹치는 계산을 하나로 합쳐 줘.", text_elements: [] }] },
    { type: "agentMessage", id: "item_a", text: REPLY, phase: null, moderation: null, memoryCitation: null, delivery: null, questions: null },
  ],
};

const THREAD: Thread = {
  id: "thr_panel_navigation", sessionId: "ses_panel_navigation", forkedFromId: null, parentThreadId: null, preview: "장바구니 합계",
  ephemeral: false, section: null, sectionEnteredAt: null, projectId: null, historyMode: "paginated", modelProvider: "openai",
  model: "gpt-6-luna", reasoningEffort: null, createdAt: T0 - 300, updatedAt: T0 - 240, recencyAt: null,
  status: { type: "idle" }, path: null, cwd: WORKSPACE, cliVersion: "0.0.0", originator: null, source: "appServer",
  threadSource: null, agentNickname: null, agentRole: null, gitInfo: null, name: "장바구니 합계 고치기", turns: [],
};

export function answer(method: string): GatewayAnswer | undefined {
  if (method === "thread/list") return { result: { data: [THREAD], nextCursor: null, backwardsCursor: null } };
  if (method === "thread/resume" || method === "thread/read") {
    return { result: { thread: THREAD, model: THREAD.model, modelProvider: "openai", serviceTier: null, cwd: WORKSPACE } };
  }
  if (method === "thread/turns/list") return { result: { data: [TURN], nextCursor: null, backwardsCursor: null } };
  return undefined;
}
