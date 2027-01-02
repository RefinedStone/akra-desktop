// plan 49 의 값 층이다 (plan 44 §5.2): 파일 다섯 개를 바꾼 작업 폴더와 커밋 둘이 있는 브랜치이다. diff 는 실제 `git diff` 의 글이다.
// 새 core 칸은 없다. 이 파일은 화면 코드(`*.tsx`)를 읽지 않는다: node 의 시험도 이 파일을 읽는다.
import { parseGitDiff, type DiffFile } from "../../src/renderer/conversation/diff";
import type { GatewayAnswer } from "../../src/renderer/scenario/scenarioBridge";
import type { GitBranchSummary, GitDiffSource, GitFileDiff, GitStatusResult } from "../../src/shared/bridge";
import type { Thread } from "../../src/shared/protocol/generated/v2/Thread";
import type { Turn } from "../../src/shared/protocol/generated/v2/Turn";

export const WORKSPACE = "/work/shop-web";
export const BRANCH = "fix/cart-total";
export const REPLY = "할인 계산을 discount.ts 하나로 옮겼습니다. 시험 13개가 통과했습니다.";
const T0 = Date.UTC(2026, 11, 23, 3, 0, 0) / 1000;

const DIFFS = [
  { path: "package.json", status: "M ", text: `diff --git a/package.json b/package.json
index f428259..14407d5 100644
--- a/package.json
+++ b/package.json
@@ -1,6 +1,6 @@
 {
   "name": "shop-web",
   "scripts": {
-    "test": "vitest run"
+    "test": "vitest run --coverage"
   }
 }
` },
  { path: "src/cart.ts", status: " M", text: `diff --git a/src/cart.ts b/src/cart.ts
index a1c834c..bd590e4 100644
--- a/src/cart.ts
+++ b/src/cart.ts
@@ -1,5 +1,6 @@
 import type { Item } from "./item";
-import { applyCoupon, type Coupon } from "./coupon";
+import type { Coupon } from "./coupon";
+import { discounted } from "./discount";
 
 export interface Cart {
   readonly items: readonly Item[];
@@ -15,12 +16,8 @@ export function shipping(cart: Cart): number {
 }
 
 export function total(cart: Cart): number {
-  let amount = subtotal(cart);
-  if (cart.coupon) {
-    const rate = cart.coupon.percent / 100;
-    amount = amount - Math.floor(amount * rate);
-  }
-  return amount + shipping(cart);
+  const amount = subtotal(cart);
+  return discounted(amount, cart.coupon) + shipping(cart);
 }
 
 export function isEmpty(cart: Cart): boolean {
@@ -28,7 +25,5 @@ export function isEmpty(cart: Cart): boolean {
 }
 
 export function itemCount(cart: Cart): number {
-  let count = 0;
-  for (const item of cart.items) count += item.quantity;
-  return count;
+  return cart.items.reduce((count, item) => count + item.quantity, 0);
 }
` },
  { path: "src/coupon.ts", status: " M", text: `diff --git a/src/coupon.ts b/src/coupon.ts
index b94c6af..50a33fa 100644
--- a/src/coupon.ts
+++ b/src/coupon.ts
@@ -1,3 +1,5 @@
+import { discounted } from "./discount";
+
 export interface Coupon {
   readonly code: string;
   readonly percent: number;
@@ -5,9 +7,9 @@ export interface Coupon {
 }
 
 export function applyCoupon(amount: number, coupon: Coupon): number {
-  return amount - Math.floor(amount * (coupon.percent / 100));
+  return discounted(amount, coupon);
 }
 
 export function isExpired(coupon: Coupon, now: number): boolean {
-  return coupon.expiresAt < now;
+  return coupon.expiresAt <= now;
 }
` },
  { path: "src/discount.ts", status: " A", text: `diff --git a/src/discount.ts b/src/discount.ts
new file mode 100644
index 0000000..719343a
--- /dev/null
+++ b/src/discount.ts
@@ -0,0 +1,7 @@
+import type { Coupon } from "./coupon";
+
+/** 쿠폰을 적용한 금액이다. 1원 아래는 버린다. */
+export function discounted(amount: number, coupon: Coupon | null): number {
+  if (!coupon) return amount;
+  return amount - Math.floor((amount * coupon.percent) / 100);
+}
` },
  { path: "test/cart.test.ts", status: " M", text: `diff --git a/test/cart.test.ts b/test/cart.test.ts
index 22facd7..ad1c505 100644
--- a/test/cart.test.ts
+++ b/test/cart.test.ts
@@ -4,3 +4,8 @@ import { total } from "../src/cart";
 test("쿠폰이 없으면 배송비만 더한다", () => {
   expect(total({ items: [{ price: 10_000, quantity: 1 }], coupon: null })).toBe(13_000);
 });
+
+test("쿠폰의 할인을 배송비보다 먼저 계산한다", () => {
+  const coupon = { code: "WINTER", percent: 10, expiresAt: 0 };
+  expect(total({ items: [{ price: 10_000, quantity: 1 }], coupon })).toBe(12_000);
+});
` },
] as const;

export interface ReviewFile {
  readonly path: string;
  /** `package.json` 하나만 스테이지에 있다. 비교 기준을 바꾸면 목록이 달라진다. */
  readonly staged: boolean;
  readonly isNew: boolean;
  readonly added: number;
  readonly removed: number;
  /** 변경 한 곳(hunk)마다 따로 그린다: 이전/다음 변경 단추가 그 자리로 간다. */
  readonly hunks: readonly DiffFile[];
}

/** 파일의 변경을 한 곳씩 나눈다. */
function splitHunks(file: DiffFile): DiffFile[] {
  const starts = file.lines.flatMap((line, index) => line.kind === "hunk" ? [index] : []);
  return starts.map((start, index) => ({ ...file, lines: file.lines.slice(start, starts[index + 1]) }));
}

export const FILES: readonly ReviewFile[] = DIFFS.map(({ path, status, text }) => {
  const file = parseGitDiff(text)[0]!;
  return { path, staged: status.startsWith("M"), isNew: status === " A", added: file.added, removed: file.removed, hunks: splitHunks(file) };
});

export type Compare = Exclude<GitDiffSource, "untracked" | "worktree_file">;
export const COMPARE: readonly { readonly id: Compare; readonly label: string }[] = [
  { id: "head_worktree", label: "모든 변경" },
  { id: "head_index", label: "스테이지한 변경만" },
  { id: "index_worktree", label: "스테이지 안 한 변경만" },
];
export const filesOf = (compare: Compare) => FILES.filter((file) => compare === "head_worktree" || file.staged === (compare === "head_index"));

export const GIT_STATUS: GitStatusResult = {
  ok: true, branch: BRANCH, truncated: false,
  files: FILES.map(({ path, added, removed }, index) => ({ path, originalPath: null, status: DIFFS[index]!.status, untracked: false, directory: false, added, removed })),
};

const commit = (sha: string, subject: string, minutes: number) => ({ sha: sha.repeat(8), shortSha: sha.slice(0, 5) + sha.slice(0, 2), subject, author: "Tester", committedAt: T0 - minutes * 60, pushed: false });
export const SUMMARY = {
  ok: true, branch: BRANCH, remoteBranch: null, headOid: "c41d2".repeat(8), hasUnpushedCommits: true, repository: "example/shop-web", base: "origin/main",
  commits: [commit("c41d2", "test: 배송비 경계 시험을 더한다", 40), commit("9b07e", "refactor: 합계 계산을 나눈다", 55)],
  truncated: false, pullRequest: null, pullRequestError: null,
} satisfies GitBranchSummary;

/** 단계가 처음에 갖는 상태이다: 본 파일과 연 파일. */
export function startAt(stage: string): { readonly reviewed: readonly string[]; readonly open: string | null } {
  if (stage === "done") return { reviewed: FILES.map((file) => file.path), open: null };
  return stage === "open" ? { reviewed: [], open: null } : { reviewed: ["package.json"], open: "src/cart.ts" };
}

const TURN: Turn = {
  id: "turn_1", rootTurnId: null, itemsView: "full", status: "completed", error: null,
  startedAt: T0 - 300, completedAt: T0 - 240, durationMs: 60_000,
  items: [
    { type: "userMessage", id: "item_u", clientId: null, content: [{ type: "text", text: "겹치는 할인 계산을 하나로 합쳐 줘.", text_elements: [] }] },
    { type: "agentMessage", id: "item_a", text: REPLY, phase: null, moderation: null, memoryCitation: null, delivery: null, questions: null },
  ],
};

const THREAD: Thread = {
  id: "thr_review_panel", sessionId: "ses_review_panel", forkedFromId: null, parentThreadId: null, preview: "장바구니 합계",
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

/** 지금 제품의 패널이 파일 하나의 diff 를 읽을 때의 답이다. */
export function fileDiff(path: string): GitFileDiff {
  const content = { status: "complete", hash: "0".repeat(40), lineCount: 40, lineEnding: "lf" } as const;
  return {
    kind: "gitDiff", text: DIFFS.find((file) => file.path === path)?.text ?? "", truncated: false,
    snapshot: { source: "head_worktree", snapshotId: "5f1c9a7e20b4", headOid: SUMMARY.headOid, path, originalPath: null, contentStatus: "complete",
      contents: { capturedAt: new Date(T0 * 1000).toISOString(), root: WORKSPACE, indexFingerprint: "0", old: content, new: content } },
  };
}
