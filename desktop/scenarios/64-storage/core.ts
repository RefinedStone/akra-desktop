// plan 64 의 값 층이다 (plan 44 §5.2): 512GB 디스크가 거의 찬 개발 PC 하나이다. 이름과 크기는 지어냈다.
// 이 파일은 화면 코드(`*.tsx`)를 읽지 않는다: node 의 시험도 이 파일을 읽는다.
import type { GatewayAnswer } from "../../src/renderer/scenario/scenarioBridge";
import type { ExtensionJob, StorageCleanup, StorageCleanupItem, StorageHotspot, StorageNode, StoragePage, StorageSnapshot } from "../../src/renderer/storage/storageTypes";
import type { Thread } from "../../src/shared/protocol/generated/v2/Thread";
import type { Turn } from "../../src/shared/protocol/generated/v2/Turn";

export const WORKSPACE = "/work/shop-api";
export const REPLY = "재고 확인과 차감을 한 트랜잭션으로 묶었습니다.";
const now = Date.now(), T0 = Math.floor(now / 1000);

const THREAD: Thread = {
  id: "thr_stock", sessionId: "ses_stock", forkedFromId: null, parentThreadId: null, preview: "재고가 음수가 되는 주문", ephemeral: false, section: null, sectionEnteredAt: null,
  projectId: null, historyMode: "paginated", modelProvider: "openai", model: "gpt-6-luna", reasoningEffort: null, createdAt: T0 - 90_000,
  updatedAt: T0 - 120, recencyAt: null, status: { type: "idle" }, path: null, cwd: WORKSPACE,
  cliVersion: "0.0.0", originator: null, source: "appServer", threadSource: null, agentNickname: null, agentRole: null, gitInfo: null, name: "재고가 음수가 되는 주문", turns: [],
};
const TURN: Turn = {
  id: "turn_1", rootTurnId: null, itemsView: "full", status: "completed", error: null, startedAt: T0 - 300, completedAt: T0 - 240, durationMs: 60_000,
  items: [
    { type: "userMessage", id: "item_u", clientId: null, content: [{ type: "text", text: "재고가 음수가 되지 않게 고쳐 줘.", text_elements: [] }] },
    { type: "agentMessage", id: "item_a", text: REPLY, phase: null, moderation: null, memoryCitation: null, delivery: null, questions: null },
  ],
};

const MIB = 1024n * 1024n, GIB = 1024n * MIB;
const SCAN = { snapshot_id: "scan-1", revision: 1 };
export const ANALYZED_AT = now - 3 * 3_600_000;
export const VOLUME = { id: "volume-c", label: "C:\\", root_path: "C:\\", kind: "local", supported: true };
export const CAPACITY = (476n * GIB).toString(), FREE = (23_962n * MIB).toString();

type Entry = { name: string; gib?: number; kind?: StorageNode["kind"]; reasons?: readonly (readonly [string, string])[]; guess?: string; children?: Entry[] };
const files = (gib: number): Entry => ({ name: "직속 파일", gib, kind: "direct_files" });
const file = (name: string, gib: number): Entry => ({ name, gib, kind: "file" });
/** `gib` 만 있는 폴더는 그 안에 파일만 있다. */
const dir = (name: string, gib: number | Entry[], rest: Partial<Entry> = {}): Entry => ({ name, children: typeof gib === "number" ? [files(gib)] : gib, ...rest });
const target = (gib: number) => dir("target", gib, { guess: "candidate_target" }), modules = (gib: number) => dir("node_modules", gib, { guess: "candidate_node_modules" });
const SEEN = [["status_unknown", "크기와 시각만 보았습니다."]] as const;
const worktree = (name: string, branch: string, gib: number, reasons: readonly (readonly [string, string])[]) =>
  dir(name, [target(gib), modules(1.9), dir(".git", 0.1), dir("src", 0.2), files(0.1)], { reasons: [...reasons, ["linked_worktree", "shop-api"], ["branch", branch], ...SEEN] });

const TREE = dir("C:\\", [
  dir("Users", [dir("minji", [
    dir("work", [
      dir("shop-api", [target(38.4), dir(".git", 2.6), dir("data", 3.1), dir("src", 0.4), files(0.2)],
        { reasons: [["repository_active_session", "대화 1개"], ["untracked_files", "파일 3개"], ["main_checkout", "shop-api"], ["branch", "dev"], ...SEEN] }),
      dir("shop-api-worktrees", [
        worktree("coupon-rounding", "fix/coupon-rounding", 21.7, [["upstream_observed", "origin 과 같음"]]),
        worktree("reserve-table", "feat/reserve-table", 19.8, [["local_commits", "커밋 2개"], ["untracked_files", "파일 1개"]]),
        worktree("page-two", "fix/page-two", 17.2, [["upstream_observed", "origin 과 같음"]]),
      ]),
      dir("shop-web", [modules(2.1), dir(".next", 1.4), dir(".git", 0.8), dir("src", 0.3)], { reasons: [["main_checkout", "shop-web"], ["branch", "main"], ...SEEN] }),
      dir("island-game", [dir("Library", 24.6, { guess: "candidate_library" }), dir("Assets", 11.8), dir(".git", 6.4), files(0.1)], { reasons: [["index_changes", "파일 4개"], ["main_checkout", "island-game"], ["branch", "main"], ...SEEN] }),
    ]),
    dir("AppData", [dir("Local", [dir("Docker", [dir("wsl", [file("ext4.vhdx", 41)])]), dir("npm-cache", 6.2), dir("Temp", 8.3), dir("Packages", 5.4), dir("Programs", 4.7)]), dir("Roaming", 9.6)]),
    dir(".cargo", [dir("registry", 5.1), dir("bin", 0.6)]),
    dir(".rustup", 4.2),
    dir("Downloads", [file("ubuntu-26.04.iso", 6.1), file("dataset-2026-10.zip", 12.9), files(9.3)]),
    dir("Videos", [file("녹화 2026-11-02.mp4", 18.4), file("녹화 2026-11-19.mp4", 14.7), files(6.9)]),
    dir("Documents", 3.8),
  ])]),
  dir("Windows", [dir("WinSxS", 12.4), dir("System32", 9.8), dir("Installer", 5.7), files(3.6)]),
  dir("Program Files", [dir("Unity", 14.9), dir("Microsoft Visual Studio", 11.2), dir("Docker", 3.3), files(6.4)]),
  dir("ProgramData", 7.9),
  file("pagefile.sys", 12), file("hiberfil.sys", 6.4),
]);

/** 분석 결과의 노드이다. 비율과 합계는 제품의 규칙과 같은 정수로 셈한다. */
const NODES: StorageNode[] = [];
const PATHS = new Map<string, string>();
function add(entry: Entry, parent: { id: string; path: string } | null): bigint {
  const id = `n${NODES.length + 1}`, path = !parent ? entry.name : `${parent.path}${parent.path.endsWith("\\") ? "" : "\\"}${entry.name}`;
  const kind = entry.kind ?? "directory";
  const node: StorageNode = {
    ...SCAN, id, parent_id: parent?.id ?? null, name: entry.name, kind, allocated_bytes: "0", known_allocated_bytes: "0", logical_bytes: "0",
    ratio: { numerator_bytes: null, denominator_bytes: null, reason: parent ? null : "root", provisional: false }, state: "complete", issues: [],
    protection: (entry.reasons ?? []).map(([code, detail]) => ({ code, detail, observed_at: new Date(ANALYZED_AT).toISOString() })),
    classification: entry.guess ? [{ kind: entry.guess, evidence: "이름과 옆의 파일로 짐작했습니다." }] : [],
  };
  NODES.push(node);
  PATHS.set(id, path);
  // 파일은 목록에만 있고, 합계에는 "직속 파일" 한 줄로 들어간다.
  const listed = (entry.children ?? []).filter((child) => child.kind === "file"), direct = (entry.children ?? []).filter((child) => child.kind === "direct_files");
  for (const child of listed) add(child, { id, path });
  const together = [...listed, ...direct].reduce((sum, child) => sum + (child.gib ?? 0), 0);
  const parts = [...(entry.children ?? []).filter((child) => (child.kind ?? "directory") === "directory"), ...(together ? [files(together)] : [])];
  const total = parts.length ? parts.reduce((sum, child) => sum + add(child, { id, path }), 0n) : BigInt(Math.round((entry.gib ?? 0) * 1024)) * MIB;
  node.allocated_bytes = node.known_allocated_bytes = node.logical_bytes = total.toString();
  return total;
}
add(TREE, null);
for (const node of NODES) if (node.parent_id) node.ratio = { ...node.ratio, numerator_bytes: node.known_allocated_bytes, denominator_bytes: nodeOf(node.parent_id).known_allocated_bytes };

export const ROOT = NODES[0]!;
export function nodeOf(id: string): StorageNode { return NODES.find((node) => node.id === id)!; }
export const pathOf = (id: string): string => PATHS.get(id)!;
export const sizeOf = (node: StorageNode): bigint => BigInt(node.known_allocated_bytes);
const bySize = (left: StorageNode, right: StorageNode) => sizeOf(left) === sizeOf(right) ? 0 : sizeOf(left) > sizeOf(right) ? -1 : 1;
/** 폴더와 파일 묶음이다. 합이 부모와 같다. */
export const childrenOf = (id: string): StorageNode[] => NODES.filter((node) => node.parent_id === id && node.kind !== "file").sort(bySize);
export const filesOf = (id: string): StorageNode[] => NODES.filter((node) => node.parent_id === id && node.kind === "file").sort(bySize);
export function ancestorsOf(id: string): StorageNode[] {
  const chain: StorageNode[] = [];
  for (let node: StorageNode | undefined = nodeOf(id); node; node = node.parent_id ? nodeOf(node.parent_id) : undefined) chain.unshift(node);
  return chain;
}
/** 시안이 제안하는 조회이다: 디스크 전체에서 분석기가 종류를 짐작한 폴더를 모은다. 짐작한 값은 지금의 색인에 있다. */
export const guessedFolders = (): StorageNode[] => NODES.filter((node) => node.classification.length > 0).sort(bySize);
/** 시안이 제안하는 조회이다: Git 이 worktree 로 등록한 폴더를 모은다. */
export const worktrees = (): StorageNode[] => NODES.filter((node) => node.protection.some(({ code }) => code === "linked_worktree")).sort(bySize);

/** 제품의 큰 폴더 요약에서 폴더인 것이다. */
export const bigFolders = (): StorageNode[] => hotspots().filter(({ role }) => role === "folder").map(({ node }) => node).filter((node) => sizeOf(node) >= 5n * GIB);

const snapshot = (): StorageSnapshot => ({ schema_version: 1, id: SCAN.snapshot_id, revision: 1, volume_id: VOLUME.id, root_node_id: ROOT.id, state: "complete", started_at: ANALYZED_AT - 95_000, finished_at: ANALYZED_AT, files_scanned: 2_184_306, directories_scanned: 318_442, issues: [] });
export const PROGRESS = { files_scanned: 812_440, directories_scanned: 104_218, volume_id: VOLUME.id };
const job = (running: boolean): ExtensionJob => ({ id: "job-1", extension: "akra.storage-analysis", action: "scan", state: running ? "running" : "completed", generation: 0, revision: 1, sequence: 1, progress: PROGRESS, result: running ? null : snapshot(), error: null, cleanup: "pending", created_at_ms: ANALYZED_AT - 95_000, updated_at_ms: ANALYZED_AT });
const page = <T>(items: T[]): StoragePage<T> => ({ ...SCAN, items, total_count: items.length, next_cursor: null });

/** 제품의 큰 폴더 요약과 같은 기준이다 (`hotspots.rs`): 1GiB 이상이거나, 256MiB 이상이면서 부모의 20% 이상이면 내려간다. */
function hotspots(): StorageHotspot[] {
  const found: StorageHotspot[] = [], visit = (node: StorageNode) => {
    const size = sizeOf(node), next = childrenOf(node.id).filter((child) => child.kind === "directory" && (node.id === ROOT.id || sizeOf(child) >= GIB || (sizeOf(child) >= 256n * MIB && sizeOf(child) * 100n >= size * 20n)));
    const rest = size - next.reduce((sum, child) => sum + sizeOf(child), 0n);
    if (next.length === 0) found.push({ node, role: "folder", reason: "no_child_above_threshold", included_bytes: size.toString(), provisional: false });
    else if (rest > 0n) found.push({ node, role: "remainder", reason: "direct_shared_and_unexpanded_children", included_bytes: rest.toString(), provisional: false });
    next.forEach(visit);
  };
  visit(ROOT);
  return found.sort((left, right) => BigInt(left.included_bytes) > BigInt(right.included_bytes) ? -1 : 1);
}

/** 제품의 모으는 조회와 같은 답이다 (`cleanup_candidates`). worktree 의 합계는 앞의 묶음이 센 크기를 뺀다. */
function cleanup(): StorageCleanup {
  const items = (nodes: StorageNode[]): StorageCleanupItem[] => nodes.map((node) => ({ node, path: pathOf(node.id),
    repository: ancestorsOf(node.id).reverse().find(({ protection }) => protection.length > 0) ?? null,
    main_checkout: node.protection.some(({ code }) => code === "linked_worktree") ? "C:/Users/minji/work/shop-api" : null }));
  const group = (nodes: StorageNode[], bytes: bigint) => ({ items: items(nodes), total_count: nodes.length, total_bytes: bytes.toString(), provisional: false });
  const sum = (nodes: StorageNode[]) => nodes.reduce((total, node) => total + sizeOf(node), 0n);
  const guessed = guessedFolders(), trees = worktrees(), inTrees = guessed.filter((node) => ancestorsOf(node.id).some(({ id }) => trees.some((tree) => tree.id === id)));
  const large = bigFolders().filter((node) => node.classification.length === 0);
  return { ...SCAN, rebuildable: group(guessed, sum(guessed)), worktrees: group(trees, sum(trees) - sum(inTrees)), large: group(large, sum(large)) };
}

function storage(action: string, input: Record<string, string>, stage: string): unknown {
  const node = input.node_id ?? "";
  switch (action) {
    case "volumes": return { volumes: stage === "nodrive" ? [] : [{ ...VOLUME, capacity_bytes: CAPACITY, available_bytes: FREE }] };
    case "jobs": return { jobs: stage === "first" || stage === "nodrive" ? [] : [job(stage === "running")] };
    case "snapshot": return snapshot();
    case "get_node": return nodeOf(node);
    case "list_children": return page(childrenOf(node));
    case "list_files": return page(filesOf(node));
    case "find_hotspots": return page(hotspots());
    case "cleanup_candidates": return cleanup();
    case "ancestors": return { ...SCAN, node_id: node, ancestors: ancestorsOf(node) };
    case "live_children": return { job_id: "job-1", revision: 0, root_node_id: ROOT.id, node_id: node, total_count: null, next_cursor: null, enumeration_complete: false,
      items: childrenOf(node).filter(({ kind }) => kind === "directory").map(({ id, parent_id, name }) => ({ id, parent_id, name, enumeration_complete: false })) };
    default: return undefined;
  }
}

/** `first` 는 한 번도 분석하지 않은 PC, `running` 은 분석 중, `done` 과 `folder` 는 3시간 전에 분석한 PC, `nodrive` 는 드라이브의 목록이 빈 PC 이다. */
export function answer(method: string, params: unknown, stage: string): GatewayAnswer | undefined {
  if (method === "thread/list") return { result: { data: [THREAD], nextCursor: null, backwardsCursor: null } };
  if (method === "thread/resume" || method === "thread/read") return { result: { thread: THREAD, model: THREAD.model, modelProvider: "openai", serviceTier: null, cwd: WORKSPACE } };
  if (method === "thread/turns/list") return { result: { data: [TURN], nextCursor: null, backwardsCursor: null } };
  if (method === "akra/kernel/extensions/list") return { result: [{ id: "akra.storage-analysis", version: 1, scope: "local_user", label: "저장 공간 분석기", enabled: true, desired_enabled: true, compatible: true, lifecycle: "enabled", revision: 1, generation: 0 }] };
  if (method !== "akra/kernel/extensions/call") return undefined;
  const { action, input } = params as { action: string; input?: Record<string, string> };
  const result = storage(action, input ?? {}, stage);
  return result === undefined ? undefined : { result };
}
