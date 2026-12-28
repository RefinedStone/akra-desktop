// plan 63 의 값 층이다 (plan 44 §5.2): 스킬 19개가 있는 PC 하나이다. 수와 설명의 길이는 실제 PC 를 세어 맞추었고, 이름과 글은 지어냈다.
// 이 파일은 화면 코드(`*.tsx`)를 읽지 않는다: node 의 시험도 이 파일을 읽는다.
import type { GatewayAnswer } from "../../src/renderer/scenario/scenarioBridge";
import type { Thread } from "../../src/shared/protocol/generated/v2/Thread";
import type { Turn } from "../../src/shared/protocol/generated/v2/Turn";
import { classifySkill, type SkillInstallScope, type SkillLedgerEntry, type SkillManagement, type SkillPreviewFile, type SkillRow, type SkillRuntime, type SkillsBridge } from "../../src/shared/skills";

export const WORKSPACE = "/work/shop-api";
export const REPLY = "재고 확인과 차감을 한 트랜잭션으로 묶었습니다.";
const REPOSITORY = "sample/agent-skills";
const now = Date.now(), T0 = Math.floor(now / 1000);
const at = (minutes: number) => new Date(now - minutes * 60_000).toISOString();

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

const OLD = "4b".repeat(20), NEW = "9c".repeat(20);
interface Extra { management?: SkillManagement; hash?: string; enabled?: boolean; link?: { folder: string; installed: string | null; checked?: string; failed?: string } }

/** 장부와 해시로 제품의 규칙(`classifySkill`)이 상태를 정한다. */
function rowOf(row: Omit<SkillRow, "state">): SkillRow {
  return { ...row, state: classifySkill(row.entry, row.localHash) };
}

function install(runtime: SkillRuntime, scope: SkillInstallScope, name: string, description: string, { management = "copy", hash = `h-${name}`, enabled = true, link }: Extra = {}): SkillRow {
  const folder = runtime === "claude" ? ".claude" : scope === "project" ? ".agents" : ".codex";
  const installPath = management === "plugin" ? `/home/example/.codex/plugins/market/skills/${name}` : `${scope === "project" ? WORKSPACE : "/home/example"}/${folder}/skills/${name}`;
  const identity = { runtime, host: "local" as const, scope, installPath };
  const entry: SkillLedgerEntry | null = link ? {
    identity, manifestVersion: 1, source: { repository: REPOSITORY, subPath: link.folder, policy: { kind: "branch", branch: "main" } },
    installedCommit: link.installed && OLD, installedManifestHash: link.installed,
    lastSuccess: { at: at(link.failed ? 4_320 : 12), ref: "main", commit: link.checked === link.installed ? OLD : NEW, manifestHash: link.checked ?? hash },
    lastFailure: link.failed ? { at: at(12), kind: "offline", message: link.failed } : null,
  } : null;
  return rowOf({ identity, key: `${runtime}:${scope}:${name}`, name, description, management, enabled: runtime === "codex" ? enabled : null, localHash: hash, scanError: null, entry, hasSnapshot: false });
}

const TEXT: Record<string, string> = {
  "review-checklist": "변경을 리뷰하기 전에 확인할 것을 차례로 본다. 데이터가 사라지는 길, 권한 검사, 되돌리는 방법, 시험이 없는 조건을 먼저 찾고, 찾은 것을 심각한 순서로 적는다. \"리뷰해 줘\", \"PR 봐 줘\", \"머지해도 돼?\" 같은 요청에 쓴다.",
  "release-notes": "마지막 태그 뒤의 커밋을 읽고 사용자가 알아야 할 변경만 골라 릴리스 노트를 쓴다. 내부 리팩터링과 의존성 갱신은 뺀다. 태그를 만들거나 배포하지 않는다.",
  "commit-message": "스테이징한 변경을 읽고 Conventional Commit 제목과 본문을 쓴다. 제목은 72자를 넘지 않는다.",
  "api-naming": "새 엔드포인트, 필드, 오류 코드의 이름을 저장소의 규칙에 맞춘다. 비슷한 이름이 있으면 그것을 먼저 보인다. 공개 API 의 이름을 바꿀 때에는 옛 이름을 언제까지 둘지도 정한다.",
  "sql-migration": "스키마를 바꾸는 마이그레이션을 쓴다. 잠금 시간이 긴 문장을 나누고, 되돌리는 문장을 함께 쓰고, 큰 표에는 배치로 옮기는 단계를 넣는다. 컬럼 추가, 인덱스, 표 나누기, 데이터 옮기기에 쓴다. 운영 데이터베이스에는 연결하지 않는다.",
  "test-first": "버그를 고치기 전에 실패하는 시험을 먼저 쓴다. 시험이 그 버그 때문에 실패하는지 확인하고, 고친 뒤에 같은 시험만 다시 돌린다.",
  "korean-writing": "한국어 문서와 화면의 글을 짧은 문장으로 다듬는다. 번역투와 겹치는 조사를 고친다. 뜻이 바뀌는 고침은 하지 않고, 바꾼 곳의 까닭을 함께 적는다. 문서, 오류 글, 단추 이름, PR 본문에 쓴다.",
  "screenshot-check": "고친 화면을 열어 그림으로 남기고, 전과 뒤의 그림을 나란히 놓고 다른 곳을 적는다.",
  "debug-steps": "까닭을 모르는 오류를 찾는다. 다시 일어나게 만들고, 범위를 반씩 줄이고, 까닭을 하나로 정한 뒤에 고친다. 추측으로 여러 곳을 한꺼번에 고치지 않는다.",
  "meeting-notes": "회의 기록에서 정한 것, 할 일, 맡은 사람, 날짜를 뽑는다.",
  "dotfiles-setup": "새 PC 의 셸, 편집기, git 설정을 맞춘다. 있는 설정 파일은 덮어쓰지 않는다.",
  "design-tokens": "화면의 색, 간격, 글자 크기를 디자인 토큰으로 바꾼다. 토큰에 없는 값은 바꾸지 않고 목록으로 보인다.",
  "pr-helper": "GitHub 의 PR 을 만들고, 리뷰에 답하고, 검사 결과를 읽는다.",
  "skill-creator": "새 스킬을 만들거나 있는 스킬을 고친다. 스킬의 구조, 설명을 쓰는 법, 시험하는 법을 안내한다.",
  "image-maker": "글로 설명한 그림을 만들거나 있는 그림을 고친다.",
  "shop-deploy": "shop-api 를 스테이징에 배포하는 순서이다. 마이그레이션을 먼저 적용하고, 상태 확인 주소가 답하면 트래픽을 옮긴다. 운영 배포에는 쓰지 않는다.",
  "stock-domain": "재고, 예약, 출고의 말과 규칙이다. 재고를 다루는 코드를 읽거나 고치기 전에 읽는다.",
};
const link = (name: string, installed: string | null, checked: string, failed?: string): Extra["link"] => ({ folder: `skills/${name}`, installed, checked, failed });

/** `linked` 이면 공개 저장소 하나에 출처를 연결해 둔 PC 이다. 아니면 아무것도 연결하지 않았다: 처음 여는 사람의 화면이다. */
function installs(linked: boolean): SkillRow[] {
  const from = (extra: Extra["link"]): Extra => linked ? { link: extra } : {};
  const add = (runtime: SkillRuntime, scope: SkillInstallScope, name: string, extra?: Extra) => install(runtime, scope, name, TEXT[name]!, extra);
  return [
    add("codex", "user", "review-checklist"), add("codex", "user", "release-notes", { hash: "h-release-notes-codex" }),
    add("codex", "user", "pr-helper", { management: "plugin" }), add("codex", "system", "skill-creator", { management: "system" }), add("codex", "system", "image-maker", { management: "system", enabled: false }),
    add("codex", "project", "stock-domain"),
    add("claude", "user", "review-checklist", from(link("review-checklist", "h-review-checklist", "h-review-checklist-2"))),
    add("claude", "user", "release-notes", { hash: linked ? "h-release-notes-mine" : "h-release-notes", ...from(link("release-notes", "h-release-notes", "h-release-notes-2")) }),
    add("claude", "user", "commit-message", from(link("commit-message", "h-commit-message", "h-commit-message"))), add("claude", "user", "api-naming", from(link("api-naming", "h-api-naming", "h-api-naming"))),
    add("claude", "user", "sql-migration"), add("claude", "user", "test-first", from(link("test-first", "h-test-first", "h-test-first", "GitHub 에 연결하지 못했습니다."))),
    add("claude", "user", "korean-writing"), add("claude", "user", "screenshot-check"), add("claude", "user", "debug-steps"), add("claude", "user", "meeting-notes"),
    add("claude", "user", "dotfiles-setup", { management: "symlink" }), add("claude", "user", "design-tokens", { management: "git" }),
    add("claude", "project", "shop-deploy"),
  ];
}
/** 출처를 연결해 둔 단계이다. */
const rowsOf = (stage: string): SkillRow[] => installs(stage === "update" || stage === "changes");
const shownStage = () => new URLSearchParams((globalThis as { location?: { search: string } }).location?.search).get("stage") ?? "list";
/** `SKILL.md` 의 본문과 파일 목록이다. */
function contentOf(name: string): { body: string; files: readonly string[] } {
  if (name === "review-checklist") return { files: ["SKILL.md", "checklist.md", "scripts/changed-files.sh"], body: `## 순서

1. 바뀐 파일과 바뀐 까닭을 한 문장으로 적는다.
2. 아래의 것을 먼저 찾는다.
   - 데이터가 사라지거나 두 번 쓰이는 길
   - 권한 검사가 빠진 요청
   - 되돌릴 수 없는 마이그레이션
3. 찾은 것을 심각한 순서로 적는다. 파일과 줄을 함께 적는다.

## 하지 않는 것

- 코드를 고치지 않는다. 고칠 곳만 말한다.
- 취향은 적지 않는다.` };
  return { files: ["SKILL.md"], body: `## 언제 쓰는가\n\n${TEXT[name]}\n\n## 끝내는 조건\n\n- 한 일과 하지 않은 일을 나누어 적는다.` };
}

/** 원본에서 바뀐 것이다. */
function changesOf(name: string): SkillPreviewFile[] {
  const head = `---\nname: ${name}\n---\n`;
  const files: SkillPreviewFile[] = [{ path: "SKILL.md", change: "modify", behavior: false, oldText: `${head}\n1. 바뀐 파일을 읽는다.\n2. 찾은 것을 적는다.\n`, newText: `${head}\n1. 바뀐 파일과 바뀐 까닭을 읽는다.\n2. 되돌릴 수 없는 변경을 먼저 찾는다.\n3. 찾은 것을 심각한 순서로 적는다.\n` }];
  return name === "review-checklist" ? [...files, { path: "scripts/changed-files.sh", change: "modify", behavior: true, oldText: "git diff --name-only main\n", newText: "git diff --name-only \"$(git merge-base main HEAD)\"\n" }] : files;
}

/** 저장소에서 찾은 스킬이다. 나머지 넷은 내용이 다르다. */
const SAME = ["review-checklist", "commit-message", "api-naming", "test-first", "debug-steps", "screenshot-check"], RENAMED = ["release-notes", "sql-migration"];

/** main 을 대신한다. 상태는 이 화면이 열려 있는 동안만 산다. */
let rows: SkillRow[] | null = null;
const current = () => (rows ??= rowsOf(shownStage()));
const before = new Map<string, SkillRow>();
const found = (path: string) => current().find((row) => row.identity.installPath === path)!;
const put = (next: SkillRow) => { rows = current().map((row) => row.key === next.key ? next : row); return { ok: true as const }; };
const checked = (row: SkillRow) => put(rowOf({ ...row, entry: { ...row.entry!, lastFailure: null, lastSuccess: { ...row.entry!.lastSuccess!, at: new Date().toISOString() } } }));
const connect: SkillsBridge["link"] = async ({ installPath }, { repository, subPath, policy }) => {
  const row = found(installPath), same = SAME.includes(row.name);
  return put(rowOf({ ...row, entry: {
    identity: row.identity, manifestVersion: 1, source: { repository, subPath, policy }, installedCommit: same ? NEW : null, installedManifestHash: same ? row.localHash : null,
    lastSuccess: { at: new Date().toISOString(), ref: "main", commit: NEW, manifestHash: same ? row.localHash! : `h-${row.name}-2` }, lastFailure: null,
  } }));
};
const inOrder = async <T, R>(items: readonly T[], run: (item: T) => Promise<R>): Promise<R[]> => {
  const results: R[] = [];
  for (const item of items) results.push(await run(item));
  return results;
};
export const bridge = {
  "skills.list": async () => current(),
  "skills.link": connect,
  "skills.check": async ({ installPath }) => checked(found(installPath)),
  "skills.linkAll": (links) => inOrder(links, ({ identity, source }) => connect(identity, source)),
  "skills.checkAll": (identities) => inOrder(identities, async ({ installPath }) => checked(found(installPath))),
  "skills.read": async ({ installPath }) => {
    const { name, management } = found(installPath), { body, files } = contentOf(name);
    return management === "symlink" ? { ok: false, message: "링크여서 글을 읽지 않습니다. 링크가 가리키는 폴더에서 SKILL.md 를 여세요." } : { ok: true, text: body, files: [...files], more: false };
  },
  "skills.find": async (repository) => /^[\w.-]+\/[\w.-]+$/.test(repository.trim()) ? {
    ok: true, repository, branch: "main", others: 11,
    matches: current().flatMap((row) => row.management === "copy" && !row.entry && [...SAME, ...RENAMED].includes(row.name) ? [{ key: row.key, subPath: `skills/${row.name}`, match: SAME.includes(row.name) ? "same" as const : "name" as const }] : []),
  } : { ok: false, message: "공개 GitHub 저장소를 owner/name 으로 적으세요." },
  "skills.preview": async (identity) => {
    const { name, entry, localHash } = found(identity.installPath);
    return { ok: true, preview: { identity, source: entry!.source, currentCommit: entry!.installedCommit, targetCommit: entry!.lastSuccess!.commit, targetHash: entry!.lastSuccess!.manifestHash, localHash: localHash!, files: changesOf(name) } };
  },
  "skills.apply": async ({ installPath }, { commit, targetHash }) => {
    const row = found(installPath);
    before.set(row.key, row);
    return put(rowOf({ ...row, hasSnapshot: true, localHash: targetHash, entry: { ...row.entry!, installedCommit: commit, installedManifestHash: targetHash } }));
  },
  "skills.rollback": async ({ installPath }) => put({ ...before.get(found(installPath).key)! }),
} satisfies { [K in keyof SkillsBridge as `skills.${K}`]: SkillsBridge[K] };

export function answer(method: string, _params: unknown, stage: string): GatewayAnswer | undefined {
  if (method === "thread/list") return { result: { data: [THREAD], nextCursor: null, backwardsCursor: null } };
  if (method === "thread/read" || method === "thread/resume") return { result: { thread: { ...THREAD, turns: [TURN] }, model: THREAD.model, modelProvider: "openai", cwd: WORKSPACE, reasoningEffort: null } };
  if (method === "thread/turns/list") return { result: { data: [TURN], nextCursor: null, backwardsCursor: null } };
  if (method === "skills/list") return stage === "failed" ? { error: { code: -32000, message: "failed to read the skills folder" } } : { result: { data: [] } };
  return undefined;
}
