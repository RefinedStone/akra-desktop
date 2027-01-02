import { clickTool } from "./fixtures/toolMenu.mjs";
import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { _electron as electron } from "playwright-core";
import * as fake from "../fake-gateway/fakeGateway.ts";

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const userData = await mkdtemp(join(tmpdir(), "akra-storage-e2e-"));
const localKernel = "local-user-storage-fixture", repoKernel = "repository-fixture";
const extension = "akra.storage-analysis";
const threadId = "01a1abfb-8f0a-7581-a8e4-c2953347f470";
const gib = 1024n ** 3n;
let enabled = false, revision = 0, scans = 0, grants = 0, job = null, snapshotRevision = 1, resolveBarrier = null, enteredResolve = null, invalidAllocation = false, revealFails = false, secondDrive = false;
const calls = [];
let recursiveObserved;
const reference = "akra-storage:" + Buffer.from(JSON.stringify({ grant_id: "grant-1", node_id: "target", snapshot_id: "scan-1" })).toString("base64url");
const assetsReference = "akra-storage:" + Buffer.from(JSON.stringify({ grant_id: "grant-1", node_id: "assets", snapshot_id: "scan-1" })).toString("base64url");
const protectionReasons = [
  ["akra_known_repository","An existing kernel root matched an observed directory identity; no kernel was started"],
  ["runtime_candidates_partial","The bounded existing-kernel root inventory was incomplete; absence does not mean inactive"],
  ["untracked_observed","3 observed file paths are absent from the index; ignore rules were not read or applied"],
  ["index_conflicts","2 index paths have unresolved stages"],
  ["index_paths_unknown","Index path observation failed, exceeded a bound, or contained an unsupported path; no working tree status was inferred"],
  ["status_unknown","파일 내용의 변경 여부는 비교하지 않습니다. stat·인덱스·저장소 규칙의 관측만으로 내용 동일성이나 삭제 가능 여부를 판단하지 않습니다."],
  ["worktree_stat_changes","Sent detail", { code: "stat_differs", values: ["15", "1", "2", "4", "8"] }],
  ["worktree_stat_unknown","특수 인덱스 항목 2개는 미확인입니다."],
  ["untracked_files","Sent detail of a newer Gateway", { code: "from_a_newer_gateway", values: ["4"] }],
  ["ignore_rules_observed","저장소 규칙으로 5개를 제외했습니다. 전역 exclude는 읽지 않았습니다."],
  ["git_operation_locked","Git 작업 잠금 경로 1개가 존재합니다."],
  ["future_protection_reason","추가로 확인한 보호 근거"],
].map(([code, detail, text]) => ({ code, detail, text, observed_at: "2026-11-23T00:00:00Z" }));
const snapshot = () => ({ schema_version: 1, id: "scan-1", revision: snapshotRevision, volume_id: "volume-c-stable", root_node_id: "root", state: "complete", started_at: 1, finished_at: 2, files_scanned: 3 + snapshotRevision, directories_scanned: 6, issues: [] });
const fixtureBytes = (id, amount) => id === "tiny" ? 1n : gib * BigInt(amount) - (id === "cache" || id === "cache-direct" ? 1n : 0n);
const node = (id, amount, parent = "root", kind = "directory") => ({ snapshot_id: "scan-1", revision: snapshotRevision, id, parent_id: parent,
  name: ({ root: "예시 worktree", target: "target", assets: "assets", direct: "Files in this folder", file: "huge-cache.bin", file2: "small-cache.bin", "target-direct": "Files in this folder", cache: "cache", tiny: "one-byte", zero: "zero-byte", "cache-direct": "cache 직속 파일" })[id] ?? id,
  kind, allocated_bytes: fixtureBytes(id, amount).toString(), known_allocated_bytes: fixtureBytes(id, amount).toString(), logical_bytes: fixtureBytes(id, amount).toString(),
  ratio: { numerator_bytes: fixtureBytes(id, amount).toString(), denominator_bytes: parent ? fixtureBytes(parent, ({ root: 12, target: 9, assets: 2, cache: 2 })[parent] ?? 12).toString() : null, reason: parent ? null : "root", provisional: false },
  state: "complete", issues: [], protection: id === "root" ? [protectionReasons[1], { code: "akra_known_repository", detail: "An existing kernel root matched an observed directory identity; no kernel was started", observed_at: "2026-11-23T00:00:00Z" }] : id === "target" ? protectionReasons : [], classification: id === "target" ? [{ kind: "candidate_target", evidence: "Sibling marker Cargo.toml and directory name target; this is classification, not deletion permission" }] : [],
});
const nodes = () => [node("root", invalidAllocation ? 8 : 12, null), node("target", 9), node("assets", 2), node("cache", 2, "assets"), node("tiny", 0, "assets"), node("zero", 0, "assets"), node("cache-direct", 2, "cache", "direct_files"), node("target-direct", 9, "target", "direct_files"), node("direct", 1, "root", "direct_files"), node("file", 8, "target", "file"), node("file2", 1, "target", "file")].map(item => invalidAllocation && item.id === "root" ? { ...item, allocated_bytes: "invalid", known_allocated_bytes: "invalid" } : item);
const page = items => ({ snapshot_id: "scan-1", revision: snapshotRevision, items, total_count: items.length, next_cursor: null });
const baseThread = structuredClone(fake.loadReplayTable(fake.INTERRUPTED_TURN_RECORDING).get("thread/resume").result);
baseThread.thread.turns = [{ id: "storage-answer", status: "completed", itemsView: "full", startedAt: 1, completedAt: 2, durationMs: 1, error: null, items: [
  { type: "agentMessage", id: "storage-evidence-answer", text: `target은 9 GiB로 worktree 12 GiB의 75%입니다. [target 75%](${reference}) [assets](${assetsReference})`, phase: "final_answer", memoryCitation: null, delivery: null, questions: null },
]}];
/** 대화를 읽는 답을 미룬다. */
let heldThread = null;
const gateway = await fake.startFakeGateway(fake.uniqueTestEndpoint(), [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  readThread: () => structuredClone(baseThread),
  appServer: (method) => heldThread && (method === "thread/resume" || method === "thread/read") ? { result: structuredClone(baseThread), replyAfter: heldThread } : undefined,
  kernel: { kernel: repoKernel, queries: {}, onRequest(method, params) {
    if (method === "akra/kernel/extensions/attach") return { result: { kernel: localKernel, scope: "local_user", generation: "host-1" } };
    if (method === "akra/kernel/extensions/detach") return { result: {} };
    if (method === "akra/kernel/extensions/list") return { result: params.kernel === localKernel ? [
      { id: extension, version: 1, scope: "local_user", label: "저장 공간 분석기", enabled, desired_enabled: enabled, compatible: true, lifecycle: enabled ? "enabled" : "disabled", revision, generation: "host-1" },
      { id: "example.headless", version: 1, scope: "local_user", label: "화면 없는 확장", enabled: false, desired_enabled: false, compatible: false, compatibility_reason: "호스트 API 버전이 맞지 않습니다.", lifecycle: "disabled", revision: 0, generation: "host-1" },
    ] : [] };
    if (method !== "akra/kernel/extensions/call") return;
    assert.equal(params.kernel, localKernel);
    assert.equal(params.extension, extension);
    const input = params.input ?? {}; calls.push({ action: params.action, input });
    const allowed = {
      volumes: [], jobs: [], scan: ["volume_id", "options"], snapshot: ["snapshot_id"],
      configure: ["enabled", "expected_revision"], cancel: ["job_id"],
      get_node: ["snapshot_id", "node_id"], cleanup_candidates: ["snapshot_id", "limit"], ancestors: ["snapshot_id", "node_id"], reveal_path: ["snapshot_id", "node_id"],
      list_children: ["snapshot_id", "node_id", "limit", "cursor", "sort", "name_filter", "extension_filter", "recursive", "thresholds"],
      list_files: ["snapshot_id", "node_id", "limit", "cursor", "sort", "name_filter", "extension_filter", "recursive", "thresholds"],
      find_hotspots: ["snapshot_id", "node_id", "limit", "cursor", "sort", "name_filter", "extension_filter", "recursive", "thresholds"],
      share_preview: ["snapshot_id", "node_id", "thread_id"], share_create: ["preview_id", "thread_id"],
      share_revoke: ["grant_id"], resolve_evidence: ["reference", "thread_id"],
    }[params.action];
    if (allowed) assert.ok(Object.keys(input).every(key => allowed.includes(key)), "input must match native deny_unknown_fields schema: " + params.action);
    if (params.action === "configure") {
      assert.equal(input.expected_revision, revision); enabled = input.enabled; revision++;
      return { result: { enabled, revision } };
    }
    if (!enabled) return { error: { code: -32000, message: "extension_disabled" } };
    if (params.action === "volumes") return { result: { volumes: [{ id: "volume-c-stable", label: "테스트 드라이브", root_path: "C:\\", kind: "ssd", supported: true, capacity_bytes: (gib * 48n).toString(), available_bytes: (gib * 12n).toString() },
      ...(secondDrive ? [{ id: "volume-d", label: "D:\\", root_path: "D:\\", kind: "ssd", supported: true, capacity_bytes: null, available_bytes: null }] : [])] } };
    if (params.action === "jobs") return { result: { jobs: job ? [job] : [] } };
    if (params.action === "scan") {
      assert.equal(input.volume_id, "volume-c-stable"); assert.equal(typeof params.idempotency_key, "string"); scans++;
      job = { id: "job-1", extension, action: "scan", state: "completed", generation: "host-1", revision: 1, sequence: 1, progress: {}, result: snapshot(), error: null, cleanup: "complete", created_at_ms: 1, updated_at_ms: 2 };
      return { result: job };
    }
    if (params.action === "snapshot") return { result: job ? snapshot() : null };
    if (params.action === "get_node") return { result: nodes().find(item => item.id === input.node_id) };
    if (params.action === "list_children") return { result: page(nodes().filter(item => item.parent_id === input.node_id && item.kind !== "file")) };
    if (params.action === "list_files") {
      if (input.recursive) recursiveObserved?.();
      const matching = nodes().filter(item => item.kind === "file" && item.parent_id === input.node_id
        && (!input.name_filter || item.name.includes(input.name_filter))
        && (!input.extension_filter || item.name.endsWith(input.extension_filter.replace(/^\./, ""))));
      const start = input.cursor === "files:1" ? 1 : 0;
      return { result: { ...page(matching.slice(start, start + 1)), total_count: matching.length, next_cursor: start + 1 < matching.length ? "files:1" : null } };
    }
    if (params.action === "find_hotspots") return { result: page([{ node: node("target", 9), role: "folder", reason: "1 GiB 이상", included_bytes: (gib * 9n).toString(), provisional: false }, { node: node("cache", 2, "assets"), role: "folder", reason: "큰 자식", included_bytes: (gib * 2n - 1n).toString(), provisional: false }]) };
    if (params.action === "reveal_path" && revealFails) return { error: { code: -32000, message: "storage_path_changed" } };
    if (params.action === "cleanup_candidates") {
      const item = (each, path) => ({ node: each, path, repository: each.protection.length ? each : null, main_checkout: null });
      const group = (items, provisional = false) => ({ items, total_count: items.length, total_bytes: items.reduce((sum, each) => sum + BigInt(each.node.known_allocated_bytes), 0n).toString(), provisional });
      const second = { ...node("web", 2), name: "target", state: "partial", classification: node("target", 9).classification };
      return { result: { snapshot_id: "scan-1", revision: snapshotRevision, rebuildable: group([item(node("target", 9), "C:\\shop\\target"), item(second, "C:\\web\\target")], true),
        worktrees: group([]), large: group([item(node("cache", 2, "assets"), "C:\\shop\\assets\\cache")]) } };
    }
    if (params.action === "ancestors") {
      const chain = [], all = nodes(); let current = all.find(item => item.id === input.node_id);
      while (current) { chain.unshift(current); current = all.find(item => item.id === current.parent_id); }
      return { result: { snapshot_id: "scan-1", node_id: input.node_id, ancestors: chain } };
    }
    if (params.action === "share_preview") {
      assert.equal(input.thread_id, threadId);
      return { result: { id: "preview-1", snapshot_id: "scan-1", revision: snapshotRevision, node_id: input.node_id, thread_id: threadId, root: node("root", 12, null), shared_fields: ["Sent names", "Sent field of a newer Gateway"], shared_field_codes: ["names", "from_a_newer_gateway"], expires_at_ms: Date.now() + 60000 } };
    }
    if (params.action === "share_create") {
      assert.equal(input.preview_id, "preview-1"); grants++;
      return { result: { id: "grant-1", host_id: localKernel, thread_id: threadId, snapshot_id: "scan-1", revision: snapshotRevision, root_node_id: "root", expires_at_ms: Date.now() + 60000, reference, prompt: "공유한 저장 공간: grant-1, root. 이 폴더에서 큰 항목을 설명해 주세요." } };
    }
    if (params.action === "share_revoke") { grants = 0; return { result: {} }; }
    if (params.action === "resolve_evidence") {
      enteredResolve?.();
      if (!job?.result) return { error: { code: -32000, message: "storage_snapshot_unavailable" } };
      if (!grants) return { error: { code: -32000, message: "공유가 해제되었습니다." }, replyAfter: resolveBarrier ?? undefined };
      const targetId = input.reference === assetsReference ? "assets" : "target";
      return { result: { snapshot_id: "scan-1", revision: 1, node_id: targetId, ancestors: [node("root", 12, null)], node: nodes().find(item => item.id === targetId) }, replyAfter: input.reference === reference ? resolveBarrier ?? undefined : undefined };
    }
    if (params.action === "cancel") return { result: job };
    return { error: { code: -32602, message: "unknown fixture action " + params.action } };
  } },
});
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: gateway.endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: userData };
delete env.ELECTRON_RUN_AS_NODE;
let app, secondApp;
const secondUserData = await mkdtemp(join(tmpdir(), "akra-storage-second-e2e-"));
try {
  app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [root, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
  const view = await app.firstWindow({ timeout: 30_000 });
  view.setDefaultTimeout(15_000);
  await view.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor();
  await clickTool(view, "extensions-manage");
  const setting = view.getByTestId("settings-row-akra.storage-analysis");
  await setting.getByRole("button", { name: "켜기", exact: true }).click();
  await setting.getByRole("button", { name: "열기", exact: true }).click();
  const panel = view.getByRole("region", { name: "저장 공간 분석기", exact: true });
  await panel.getByRole("button", { name: "분석", exact: true }).waitFor();
  assert.equal(scans, 0, "enable and mount do not start scans");
  await panel.getByRole("button", { name: "분석", exact: true }).click();
  const partlyKnown = panel.getByTestId("storage-partly-known");
  const free = panel.getByTestId("storage-free"), rebuildable = free.getByRole("region", { name: "다시 만들 수 있어 보이는 폴더", exact: true });
  await rebuildable.waitFor();
  assert.equal(scans, 1);
  assert.equal(await partlyKnown.innerText(), "Akra 가 쓰는 저장소를 모두 확인하지 못했습니다", "a limit of the whole analysis is not on one folder");
  assert.match(await panel.innerText(), /12\.0 GiB 남음 \/ 48\.0 GiB/);
  assert.match(await panel.innerText(), /디스크 사용량은 분석한 합계보다 24\.0 GiB 많습니다/, "the difference is stated without one invented reason");
  assert.match(await rebuildable.innerText(), /2개 · 최소 11\.0 GiB[\s\S]*shop\\target[\s\S]*Cargo 의 빌드 결과[\s\S]*web\\target/, "folders with the same name show the folder above them, and a partial total is a minimum");
  assert.match(await rebuildable.locator('[data-node-id="target"]').innerText(), /Git 작업의 잠금 파일이 있습니다/);
  assert.match(await free.getByRole("region", { name: "그 밖의 큰 폴더", exact: true }).innerText(), /C:\\shop\\assets\\cache/);
  assert.equal(await free.getByRole("region", { name: "Git worktree", exact: true }).count(), 0, "an empty group is not shown");

  // 목록에서 폴더 하나를 연다.
  await rebuildable.locator('[data-node-id="target"]').focus(); await view.keyboard.press("Enter");
  const detail = panel.getByRole("region", { name: "선택 항목 상세", exact: true });
  const heading = (id) => detail.locator(`h3[data-node-id="${id}"]`), focused = (id) => view.waitForFunction((node) => document.activeElement?.matches(`h3[data-node-id="${node}"]`), id);
  await focused("target");
  assert.match(await detail.innerText(), /C:\\shop\\target[\s\S]*상위 폴더의 75\.0%/);
  assert.match(await detail.innerText(), /Cargo 의 빌드 결과일 수 있습니다[\s\S]*지워도 되는지는 확인하지 않았습니다/, "a guessed kind keeps its limit next to it");
  assert.match(await detail.innerText(), /cargo clean --manifest-path "C:\\shop\\Cargo\.toml" --target-dir "C:\\shop\\target"/, "the command is text for the user");
  assert.equal(await panel.locator(".storage-cover").getByTestId("storage-partly-known").count(), 1);
  const inView = (locator) => locator.evaluate((element) => { const own = element.getBoundingClientRect(), panel = element.closest(".storage-scroll").getBoundingClientRect(); return own.top >= panel.top && own.bottom <= panel.bottom; });
  // 이 PC 의 클립보드는 바꾸지 않는다.
  await view.evaluate(() => { navigator.clipboard.writeText = async (text) => { globalThis.copied = text; }; });
  await detail.getByTestId("storage-copy").click();
  await detail.getByText("명령을 복사했습니다", { exact: false }).waitFor();
  assert.equal(await view.evaluate(() => globalThis.copied), 'cargo clean --manifest-path "C:\\shop\\Cargo.toml" --target-dir "C:\\shop\\target"');
  await view.evaluate(() => { navigator.clipboard.writeText = async () => { throw new Error("denied"); }; });
  await detail.getByTestId("storage-copy").click();
  await detail.getByText("복사하지 못했습니다", { exact: false }).waitFor();
  revealFails = true;
  await detail.getByTestId("storage-reveal").click();
  await panel.locator(".storage-cover").getByRole("alert").filter({ hasText: "분석한 뒤에 폴더가 바뀌었습니다." }).waitFor();
  revealFails = false;
  const protections = detail.getByTestId("storage-protections");
  assert.equal(await inView(protections), true, "the reasons to look at before deleting are above the actions");
  assert.match(await protections.innerText(), /Git 작업의 잠금 파일이 있습니다[\s\S]*그 밖에 확인할 점이 있습니다[\s\S]*확인하지 못한 점: /, "what the scan could not observe is counted apart, and an unknown reason counts as a finding");
  await protections.locator("summary").first().click();
  assert.equal(await protections.locator("li").count(), 12, "folding drops no reason");
  const reason = async (code) => { const row = protections.locator(`li[data-reason="${code}"]`); await row.locator("summary").click(); return row.innerText(); };
  assert.match(await reason("untracked_observed"), /무시 규칙은 적용하지 않고[\s\S]*3 observed file paths/);
  assert.match(await reason("worktree_stat_changes"), /내용이 바뀌었다고 확정한 것은 아닙니다[\s\S]*추적 경로 15개.*없음 1, 크기 2, 파일 유형·실행 권한 4, 수정·생성 시각 8/);
  assert.match(await reason("untracked_files"), /전역의 무시 규칙[\s\S]*Sent detail of a newer Gateway/);
  assert.match(await reason("status_unknown"), /지워도 되는지 판단할 수 없습니다/);
  assert.match(await reason("future_protection_reason"), /그 밖에 확인할 점[\s\S]*추가로 확인한 보호 근거/);

  // 파일의 쪽과 필터이다.
  const file = (name) => panel.getByRole("button", { name, exact: true });
  await file("huge-cache.bin").waitFor();
  await file("파일 다음 항목").click();
  await file("small-cache.bin").waitFor();
  await panel.getByLabel("파일 이름 필터").fill("missing-name");
  await file("huge-cache.bin").waitFor({ state: "hidden" });
  await panel.getByLabel("파일 이름 필터").fill("huge");
  await file("huge-cache.bin").waitFor();
  await panel.getByLabel("파일 확장자 필터").fill(".txt");
  await file("huge-cache.bin").waitFor({ state: "hidden" });
  await panel.getByLabel("파일 확장자 필터").fill(".bin");
  await file("huge-cache.bin").waitFor();
  const recursiveRead = new Promise(resolve => { recursiveObserved = resolve; });
  await panel.getByLabel("하위 파일 포함").check();
  await recursiveRead;
  await file("목록").click();
  await panel.locator(".storage-cover").waitFor({ state: "hidden" });

  // 모든 폴더에서 한 층씩 내려간다.
  const tab = (name) => panel.getByTestId(`storage-view-${name}`), crumbs = panel.getByRole("navigation", { name: "폴더의 자리", exact: true });
  const level = (id) => panel.locator(`.storage-level [data-node-id="${id}"]`);
  await tab("folders").click();
  await heading("root").waitFor();
  await level("target").focus(); await view.keyboard.press("Enter");
  await focused("target");
  await file("huge-cache.bin").focus(); await view.keyboard.press("Enter");
  await focused("file");
  assert.equal(await detail.getByTestId("storage-ask").count(), 0, "one file cannot be shared");
  assert.equal(await panel.getByLabel("파일 이름 필터").count(), 0, "a file has no contents list");
  await crumbs.getByRole("button", { name: "target", exact: true }).click();
  await focused("target");
  await panel.getByLabel("선택 폴더 트리맵 표시").check();
  await file("직속 파일, 9.0 GiB, 열기").click();
  await heading("target").waitFor();
  assert.equal(await panel.locator(".storage-treemap").getByRole("button", { name: /huge-cache/ }).count(), 0, "file detail is not counted again in the treemap");
  await crumbs.getByRole("button", { name: "예시 worktree", exact: true }).click();
  await focused("root");
  await file("assets, 2.0 GiB, 열기").click();
  await focused("assets");
  assert.equal(await panel.locator(".storage-treemap").getByRole("button", { name: /one-byte|zero-byte/ }).count(), 0, "subpixel and zero entries are not tiny click or Tab targets");
  assert.match(await level("zero").innerText(), /0 B/);
  await level("tiny").waitFor();
  await level("cache").click();
  await focused("cache");
  await crumbs.getByRole("button", { name: "assets", exact: true }).click();
  await focused("assets");
  await panel.getByLabel("선택 폴더 트리맵 표시").uncheck();
  await panel.getByRole("region", { name: "선택 폴더 트리맵", exact: true }).waitFor({ state: "hidden" });
  // 가장 좁은 패널 (360px) 에서도 폴더의 이름과 크기가 패널 안에 있다.
  const narrow = await level("cache").evaluate((row) => {
    const panelElement = row.closest(".storage-panel"), before = panelElement.style.width;
    panelElement.style.width = "360px";
    const right = panelElement.getBoundingClientRect().right, name = row.querySelector(".storage-grow").getBoundingClientRect().width, size = row.querySelector(".storage-size").getBoundingClientRect().right;
    panelElement.style.width = before;
    return { name, inside: size <= right };
  });
  assert.ok(narrow.name >= 80 && narrow.inside, `the row fits the narrowest panel: ${JSON.stringify(narrow)}`);
  await clickTool(view, "storage-toggle");
  await clickTool(view, "storage-toggle");
  await rebuildable.waitFor();
  assert.equal(scans, 1, "reopen only reads the current job");
  let releaseThread;
  heldThread = new Promise(resolve => { releaseThread = resolve; });
  await view.getByTestId("thread-entry").first().click();
  await tab("folders").click();
  await heading("root").waitFor();
  const beforeShare = calls.filter(call => call.action === "share_preview" || call.action === "share_create").length;
  assert.equal(beforeShare, 0, "click and keyboard navigation do not share");
  await panel.getByRole("button", { name: "대화에서 묻기", exact: true }).click();
  const sharePreview = panel.getByRole("region", { name: "폴더 공유 미리보기" });
  await sharePreview.waitFor();
  assert.deepEqual(await sharePreview.locator("li").allInnerTexts(), ["선택 폴더와 하위 항목의 이름·노드 ID", "Sent field of a newer Gateway"]);
  assert.equal(grants, 0, "the preview does not share");
  // 대화를 아직 읽는 중이다. 공유한 글은 그 대화의 초안에 들어가고, 다 읽은 뒤에도 남는다.
  const draft = view.getByTestId("composer-input");
  await draft.fill("Existing conversation draft");
  await panel.getByRole("button", { name: "대화 입력창에 공유", exact: true }).click();
  await panel.getByRole("button", { name: "공유 해제", exact: true }).waitFor();
  assert.equal(grants, 1);
  const shared = "Existing conversation draft\n\n공유한 저장 공간: grant-1, root. 이 폴더에서 큰 항목을 설명해 주세요.";
  assert.equal(await draft.inputValue(), shared);
  assert.equal(await view.getByTestId("composer-send").isDisabled(), true, "the conversation is still being read");
  releaseThread(); heldThread = null;
  await view.locator('[data-testid="composer-send"]:enabled').waitFor();
  assert.equal(await draft.inputValue(), shared);
  assert.ok(!gateway.receivedMethods.includes("turn/start") && !gateway.receivedMethods.includes("turn/steer"));
  await level("assets").click();
  await focused("assets");
  await tab("free").click();
  await panel.getByRole("button", { name: "공유 해제", exact: true }).waitFor();
  // 폴더를 연 채 다른 드라이브를 고르면 덮은 화면이 없어진다. 공유 해제는 남는다.
  secondDrive = true; revision++;
  gateway.sendExtensionChange(localKernel, { extension, generation: "host-1", revision, sequence: revision });
  const drive = panel.getByLabel("분석할 드라이브");
  await drive.waitFor();
  await rebuildable.locator('[data-node-id="target"]').click();
  await panel.locator(".storage-cover").getByRole("button", { name: "공유 해제", exact: true }).waitFor();
  await drive.selectOption("volume-d");
  await panel.locator(".storage-cover").waitFor({ state: "hidden" });
  await panel.getByRole("button", { name: "공유 해제", exact: true }).waitFor();
  await drive.selectOption("volume-c-stable");
  await panel.locator(".storage-cover").waitFor();
  await file("목록").click();
  await view.getByRole("button", { name: "저장 공간에서 보기 · target 75%", exact: true }).click();
  await focused("target");
  await crumbs.getByRole("button", { name: "예시 worktree", exact: true }).click();
  await focused("root");

  let release;
  const entered = new Promise(resolve => { enteredResolve = resolve; });
  resolveBarrier = new Promise(resolve => { release = resolve; });
  await view.getByRole("button", { name: "저장 공간에서 보기 · target 75%", exact: true }).click();
  await entered;
  await level("assets").click();
  release(); resolveBarrier = null; enteredResolve = null;
  // A gateway refresh is sent after the released response; wait for it through the real renderer.
  await clickTool(view, "extensions-manage");
  await view.getByTestId("settings-row-akra.storage-analysis").getByRole("button", { name: "열기", exact: true }).click();
  assert.equal(await heading("assets").count(), 1, "late evidence must preserve the newer selection");
  await tab("free").click();


  const secondEntered = new Promise(resolve => { enteredResolve = resolve; });
  resolveBarrier = new Promise(resolve => { release = resolve; });
  await view.getByRole("button", { name: "저장 공간에서 보기 · target 75%", exact: true }).click();
  await secondEntered;
  await view.getByRole("button", { name: "저장 공간에서 보기 · assets", exact: true }).click();
  await focused("assets");
  release(); resolveBarrier = null; enteredResolve = null;
  await view.evaluate(() => new Promise(resolve => requestAnimationFrame(resolve)));
  assert.equal(await heading("assets").count(), 1, "an older reference response cannot overtake a later reference click");

  const filter = panel.getByLabel("파일 이름 필터");
  await filter.fill("keep-focus");
  snapshotRevision++; revision++;
  gateway.sendExtensionChange(localKernel, { extension, generation: "host-1", revision, sequence: revision });
  const reread = calls.length;
  while (!calls.slice(reread).some(call => call.action === "ancestors")) await view.waitForTimeout(20);
  await view.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
  assert.equal(await filter.evaluate(element => element === document.activeElement), true, "later page/revision updates do not repeat an already-applied evidence focus request");
  await filter.fill("");

  if (process.env.AKRA_STORAGE_SCREENSHOT) {
    await view.getByRole("dialog").waitFor({ state: "hidden" });
    await app.evaluate(({ BrowserWindow }) => BrowserWindow.getAllWindows()[0].setSize(1440, 1440));
    await view.getByTestId("akra.storage-analysis-maximize").click();
    await tab("free").click();
    await view.evaluate(async () => {
      await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
    });
    const png = await app.evaluate(async ({ BrowserWindow }) => (await BrowserWindow.getAllWindows()[0].webContents.capturePage()).toPNG().toString("base64"));
    const { writeFile } = await import("node:fs/promises");
    await writeFile(process.env.AKRA_STORAGE_SCREENSHOT, Buffer.from(png, "base64"));
    await view.getByTestId("akra.storage-analysis-restore").click();
  }

  secondApp = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [root, ...(process.env.CI ? ["--no-sandbox"] : [])], env: { ...env, AKRA_DESKTOP_USER_DATA: secondUserData } });
  const secondView = await secondApp.firstWindow({ timeout: 30_000 });
  secondView.setDefaultTimeout(15_000);
  await secondView.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor();
  await clickTool(secondView, "storage-toggle");
  await secondView.locator('.storage-item[data-node-id="target"]').waitFor();
  assert.equal(scans, 1, "a second client reads the same existing job");

  await tab("free").click();
  invalidAllocation = true; snapshotRevision++; revision++;
  gateway.sendExtensionChange(localKernel, { extension, generation: "host-1", revision, sequence: revision });
  await view.getByRole("button", { name: "패널 다시 열기", exact: true }).waitFor();
  await view.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor();
  invalidAllocation = false; snapshotRevision++;
  await view.getByRole("button", { name: "패널 다시 열기", exact: true }).click();
  await rebuildable.waitFor();
  assert.equal(scans, 1, "panel failure and retry do not restart the shared scan");

  for (const state of ["cancelled", "expired"]) {
    job = state === "cancelled" ? { ...job, state: "cancelled", result: null } : null;
    revision++; gateway.sendExtensionChange(localKernel, { extension, generation: "host-1", revision, sequence: revision });
    await free.waitFor({ state: "hidden" });
    const reads = calls.filter(call => call.action === "resolve_evidence").length;
    await view.getByRole("button", { name: "저장 공간에서 보기 · target 75%", exact: true }).click();
    await panel.getByRole("alert").filter({ hasText: "분석 결과가 취소되었거나 만료되었습니다." }).waitFor();
    assert.doesNotMatch(await panel.getByRole("alert").innerText(), /Error:/, "an error shows its sentence without its name");
    assert.equal(calls.filter(call => call.action === "resolve_evidence").length, reads + 1);
    assert.equal(await panel.locator("[data-node-id]").count(), 0);
    assert.equal(scans, 1, "a stale reference without a snapshot only explains the failure");
  }
  enabled = false; revision++;
  gateway.sendExtensionChange(localKernel, { extension, generation: "host-1", revision, sequence: revision });
  await view.getByTestId("storage-toggle").waitFor({ state: "detached" });
  await secondView.getByTestId("storage-toggle").waitFor({ state: "detached" });
  assert.equal(scans, 1);
  await clickTool(view, "extensions-manage");
  await setting.getByRole("button", { name: "켜기", exact: true }).waitFor();
  assert.ok(!gateway.receivedMethods.includes("turn/start"));
  console.log("PASS storage: home enable, explicit scan, exact 75%, keyboard/tree/map, Korean review-needed evidence, file paging/filters, reopen, shared preview, evidence and late-response guards, two-client synchronization, panel error isolation and retry, external disable; no model calls");
} finally {
  if (secondApp) await secondApp.close();
  if (app) await app.close();
  await gateway.close();
  await rm(userData, { recursive: true, force: true, maxRetries: 5, retryDelay: 250 });
  await rm(secondUserData, { recursive: true, force: true, maxRetries: 5, retryDelay: 250 });
}
