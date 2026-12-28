// 블루프린트 화면(R10)이 쓰는 계산이다: 턴 아이템 묶기, 스레드 상태 표시, 계획과 컨텍스트 사용량.
import { beforeEach, describe, expect, it } from "vitest";

import type { PendingApproval } from "../src/renderer/conversation/approvals";
import { findTurns } from "../src/renderer/conversation/find";
import { applyNotification, contextPercent, type Transcript } from "../src/renderer/conversation/transcript";
import { activitySummary, advisoryResult, formatDuration, stepDetail, stepKind, stepLabel, stepStatus, stepSummary, webResults, stepTestId, type StepItem, turnBlocks, writtenText } from "../src/renderer/conversation/turnBlocks";
import { useDesktopStore, type WorkspaceThread } from "../src/renderer/session/desktopStore";
import { turnInWorktree } from "../src/renderer/session/turnInWorktree";
import { attentionThreads } from "../src/renderer/sidebar/threadAttention";
import { allThreads, archiveBlocked, isJustNow, relativeAge, threadMark } from "../src/renderer/sidebar/threadStatus";
import type { ThreadItem } from "../src/shared/protocol/generated/v2/ThreadItem";

const item = (fields: Record<string, unknown>) => fields as unknown as ThreadItem;
const command = (id: string, fields: Record<string, unknown> = {}) =>
  item({ type: "commandExecution", id, command: "npm test", commandActions: [], status: "completed", aggregatedOutput: null, durationMs: null, ...fields }) as StepItem;

describe("turnBlocks", () => {
  it("joins tool calls that follow each other and keeps the message order", () => {
    const blocks = turnBlocks([
      item({ type: "userMessage", id: "u", content: [{ type: "text", text: "고쳐줘" }, { type: "image", url: "data:image/png;base64,AA==" }, { type: "image", url: "https://example.com/a.png" }, { type: "localImage", path: "C:\\shots\\a.png" }, { type: "skill", name: "deliver", path: "/s/SKILL.md" }] }),
      item({ type: "reasoning", id: "r0", summary: [] }),
      item({ type: "reasoning", id: "r1", summary: ["먼저 읽는다", "그다음 고친다"] }),
      command("c1"),
      item({ type: "fileChange", id: "f1", changes: [{ path: "a.ts" }], status: "completed" }),
      item({ type: "agentMessage", id: "a1", text: "중간 보고" }),
      item({ type: "mcpToolCall", id: "m1", server: "notion", tool: "search", status: "failed" }),
      item({ type: "plan", id: "p1", text: "계획" }),
    ]);
    expect(blocks.map((block) => block.type)).toEqual(["user", "reasoning", "activity", "agent", "activity", "other"]);
    expect(blocks[0]).toMatchObject({ text: "고쳐줘", attachments: [
      { image: "data:image/png;base64,AA==" }, { label: "이미지" }, { label: "이미지 · a.png", detail: "C:\\shots\\a.png" }, { label: "스킬 · deliver" },
    ] });
    expect(blocks[1]).toMatchObject({ text: "먼저 읽는다\n그다음 고친다" });
    expect(blocks[2]).toMatchObject({ steps: [{ id: "c1" }, { id: "f1" }] });
  });

  it("shows what the person wrote instead of the file message JSON", () => {
    const file = { filePath: "src/pay/Retry.kt", sourceKind: "head_worktree", side: "new", startLine: 3, endLine: 8, before: "", selected: "code", after: "", diffExcerpt: "", partial: true, useOriginal: false, feedback: "여기서 두 번 보낸다" };
    const text = JSON.stringify({ instruction: "고쳐줘", quotedContext: [file, { ...file, endLine: 3, feedback: "" }], viewing: { kind: "commit", cwd: "/w", commit: "a".repeat(40) } }, null, 2);
    const sent = item({ type: "userMessage", id: "u", content: [{ type: "text", text }] });
    expect(turnBlocks([sent])[0]).toMatchObject({ text: "고쳐줘", attachments: [
      { label: "Retry.kt:3–8", detail: "src/pay/Retry.kt", note: "여기서 두 번 보낸다" }, { label: "Retry.kt:3" }, { label: `보던 위치 · 커밋 ${"a".repeat(12)}` },
    ] });
    const block = turnBlocks([sent])[0]!;
    expect(block.type === "user" && writtenText(block)).toBe("고쳐줘\nRetry.kt:3–8 여기서 두 번 보낸다");
    const turn = { items: [sent] } as Parameters<typeof findTurns>[0][number];
    expect([findTurns([turn], "두 번 보낸다"), findTurns([turn], "retry.kt"), findTurns([turn], "quotedContext")]).toEqual([[0], [0], []]);
  });

  it("shows JSON that only looks like a file message as it was written", () => {
    for (const value of [{ instruction: "봐", viewing: { kind: "commit" } }, { instruction: "봐", viewing: null }, { instruction: "봐", quotedContext: [] },
      { instruction: "봐", quotedContext: [{ filePath: "a", sourceKind: "b" }] }]) {
      const text = JSON.stringify(value, null, 2);
      expect(turnBlocks([item({ type: "userMessage", id: "u", content: [{ type: "text", text }] })])[0]).toMatchObject({ text, attachments: [] });
    }
  });

  it("names a step from its command action", () => {
    const read = command("c", { commandActions: [{ type: "read", command: "cat a.ts", name: "a.ts", path: "/w/a.ts" }] });
    const search = command("c", { commandActions: [{ type: "search", command: "rg x", query: "x", path: "src" }] });
    const mixed = command("c", { commandActions: [{ type: "read", command: "cat a", name: "a", path: "a" }, { type: "unknown", command: "wc" }] });
    expect([stepKind(read), stepLabel(read)]).toEqual(["read", "a.ts"]);
    expect([stepKind(search), stepLabel(search)]).toEqual(["search", "x · src"]);
    expect([stepKind(mixed), stepLabel(mixed)]).toEqual(["command", "npm test"]);
    expect(activitySummary([read, search, mixed, mixed])).toBe("파일 1개 읽음 · 검색 1회 · 명령 2개 실행");
  });

  it("names a web search step from its action", () => {
    const web = (fields: Record<string, unknown>) => item({ type: "webSearch", id: "w", query: "부천역 맛집", action: null, results: null, ...fields }) as StepItem;
    const search = web({ action: { type: "search", query: "부천역 맛집", queries: ["부천역 맛집", "부천역 카페"] } });
    const open = web({ action: { type: "openPage", url: "https://example.com/a" } });
    const find = web({ action: { type: "findInPage", url: "https://example.com/a", pattern: "영업" } });
    expect(turnBlocks([web({ id: "w1" }), web({ id: "w2" })]).map((block) => block.type)).toEqual(["activity"]);
    expect([stepKind(search), stepLabel(search), stepStatus(search, "inProgress")]).toEqual(["web", "부천역 맛집, 부천역 카페", "ok"]);
    expect(stepLabel(open)).toBe("https://example.com/a");
    expect(stepLabel(find)).toBe("영업 · https://example.com/a");
    expect(stepLabel(web({ action: { type: "other" } }))).toBe("부천역 맛집");
    expect(stepLabel(web({}))).toBe("부천역 맛집");
    expect(activitySummary([search, open])).toBe("웹 검색 2회");
  });

  it("names the pages that a web search opened, and takes only web addresses", () => {
    const page = (title: unknown, url: unknown) => ({ type: "text_result", ref_id: "r", domain: "d", snippet: "Total lines: 9", title, url });
    const web = (action: unknown, results: unknown[], query = "") => item({ type: "webSearch", id: "w", query, action, results }) as StepItem;
    const pages = [page("안내", "https://www.example.com/a"), page("안내", "https://www.example.com/a"), page("", "http://b.example/"), page("나쁜 것", "javascript:alert(1)"), page("빈 것", undefined), null, "text"];
    const open = web({ type: "openPage", url: "https://www.example.com/a" }, pages);
    expect(webResults(open)).toEqual([{ title: "안내", url: "https://www.example.com/a", host: "example.com", snippet: "" }, { title: "http://b.example/", url: "http://b.example/", host: "b.example", snippet: "" }]);
    expect([stepLabel(open), stepDetail(open).output]).toEqual(["안내 · example.com 외 1건", null]);
    expect(stepLabel(web({ type: "findInPage", url: null, pattern: "영업" }, pages.slice(0, 1)))).toBe("영업 · 안내 · example.com");
    expect(stepLabel(web({ type: "other" }, pages.slice(2)))).toBe("http://b.example/");
    expect(webResults(web({ type: "search", query: "q", queries: null }, pages, "q"))[0]?.snippet).toBe("Total lines: 9");
    expect(stepDetail(web({ type: "other" }, []))).toEqual({ output: null, error: null });
  });

  it("shows a declined step as failed", () => {
    expect(stepStatus(command("c", { status: "inProgress" }), "inProgress")).toBe("running");
    expect(stepStatus(command("c", { status: "declined" }), "completed")).toBe("failed");
  });

  it("never shows a step without a confirmed end as done (#2378)", () => {
    const running = command("c", { status: "inProgress" });
    expect(stepStatus(running, "interrupted")).toBe("interrupted");
    expect(stepStatus(running, "completed")).toBe("unknown");
    expect(stepStatus(running, "failed")).toBe("unknown");
    expect(stepStatus(command("c"), "interrupted")).toBe("ok");
    expect(stepStatus(command("c", { status: "failed" }), "interrupted")).toBe("failed");
    const search = (fields: Record<string, unknown>) => command("c", { status: "failed", exitCode: 1, command: "/bin/zsh -lc 'rg foo'", commandActions: [{ type: "search", command: "rg foo", query: "foo", path: null }], ...fields });
    expect([stepStatus(search({}), "completed"), stepDetail(search({}))]).toMatchObject(["ok", { error: null, note: expect.stringContaining("종료 코드 1") }]);
    expect(stepStatus(search({ exitCode: 2 }), "completed")).toBe("failed");
    expect(stepStatus(search({ aggregatedOutput: "rg: nope: No such file or directory (os error 2)" }), "completed")).toBe("failed");
    expect(stepStatus(item({ type: "collabAgentToolCall", id: "a", tool: "wait", status: "interrupted" }) as StepItem, "completed")).toBe("interrupted");
  });

  it("shows other tools as one common card (#2378)", () => {
    const dynamic = item({ type: "dynamicToolCall", id: "d", namespace: "akra", tool: "plan", status: "completed", contentItems: [{ type: "inputText", text: "ok" }] }) as StepItem;
    const collab = item({ type: "collabAgentToolCall", id: "a", tool: "spawnAgent", status: "inProgress" }) as StepItem;
    expect(turnBlocks([dynamic, collab])).toMatchObject([{ type: "activity", steps: [{ id: "d" }, { id: "a" }] }]);
    expect([stepKind(dynamic), stepSummary(dynamic), stepKind(collab), stepSummary(collab)]).toEqual(["tool", "akra.plan", "agent", "시작함"]);
    expect(stepDetail(dynamic)).toEqual({ output: "ok", error: null });
  });

  it("shows the ChatGPT host's notice for a tool call without a result (plan 37 C2)", () => {
    const notice = "ChatGPT 도구 호출 요청입니다. 실행 여부와 결과는 확인되지 않았습니다.";
    const call = item({ type: "mcpToolCall", id: "m", server: "Akra Tunnel", tool: "exec_command", status: "inProgress", arguments: {}, result: null, error: null, akraNotice: notice }) as StepItem;
    expect([stepKind(call), stepSummary(call)]).toEqual(["tool", "Akra Tunnel.exec_command"]);
    expect(stepDetail(call)).toEqual({ output: notice, error: null });
  });

  it("keeps the ChatGPT host's tool approval notes on the answer (plan 37 C3)", () => {
    const unknown = "tool approval tunnel-win / exec_command: Allow once was clicked, but its result is unknown (approval_unconfirmed); it is not clicked again";
    const answer = item({ type: "agentMessage", id: "a", text: "done", phase: null, memoryCitation: null, akraToolApprovals: [unknown, 7] });
    expect(turnBlocks([answer])).toEqual([{ type: "agent", id: "a", text: "done", approvals: [unknown] }]);
    expect(turnBlocks([item({ type: "agentMessage", id: "b", text: "x", phase: null, memoryCitation: null })])).toEqual([{ type: "agent", id: "b", text: "x" }]);
  });

  it("classifies only explicit shim request hints without changing the recorded item", () => {
    const request = (tool: string, args: Record<string, unknown> = {}, fields: Record<string, unknown> = {}) =>
      item({ type: "mcpToolCall", id: tool, server: "Akra Tunnel", tool, status: "inProgress", arguments: args,
        result: null, error: null, durationMs: null, akraExecution: "chatgptExecutionUnverified", ...fields }) as StepItem;
    const shell = request("exec_command", { cmd: "cargo test" }, { akraRequestKind: "command" });
    const script = request("run_script", {}, { akraRequestKind: "command" });
    const edit = request("write_file", { path: "src/lib.rs", content: "secret content" }, { akraRequestKind: "fileChange" });
    const patch = request("apply_patch", {}, { akraRequestKind: "fileChange" });
    const check = request("apply_patch", { checkOnly: true });
    const read = request("read_file");
    const unknown = request("exec_command_other", {}, { akraRequestKind: "futureKind" });
    const local = request("exec_command", {}, { akraExecution: undefined, akraRequestKind: "command", status: "completed" });
    const legacy = request("exec_command");
    const foreignCommand = request("exec_command", {}, { server: "connector_other" });
    const foreignFile = request("write_file", {}, { server: "connector_other", akraRequestKind: null });
    expect([shell, script, edit, patch, check, read, unknown, local, legacy, foreignCommand, foreignFile].map(stepKind))
      .toEqual(["command", "command", "edit", "edit", "tool", "tool", "tool", "tool", "tool", "tool", "tool"]);
    expect([shell, edit, read, local, legacy, foreignCommand, foreignFile].map(stepTestId))
      .toEqual(["item-command", "item-file-change", "item-tool", "item-tool", "item-tool", "item-tool", "item-tool"]);
    expect(shell.type).toBe("mcpToolCall");
    expect(edit.type).toBe("mcpToolCall");
    expect(stepSummary(edit)).not.toContain("secret content");
    expect(stepDetail(edit).output).not.toContain("secret content");
    expect(activitySummary([shell, edit, read, command("native")]))
      .toBe("명령 1개 실행 · 명령 요청 1개 · 파일 변경 요청 1회 · 도구 요청 1회 · 실행 미확인");
    expect(turnBlocks([shell, edit, read])).toMatchObject([{ type: "activity", steps: [shell, edit, read] }]);
  });

  it("keeps every marked ChatGPT request unverified regardless of item and turn status", () => {
    for (const status of ["inProgress", "completed", "failed", "interrupted"]) {
      const call = item({ type: "mcpToolCall", id: "c", server: "Akra Tunnel", tool: "exec_command",
        status, arguments: { cmd: "secret command" }, result: { content: [{ type: "text", text: "fake success" }] },
        error: { message: "fake failure" }, durationMs: 500, akraExecution: "chatgptExecutionUnverified" }) as StepItem;
      for (const turn of ["inProgress", "completed", "failed", "interrupted"] as const) {
        expect(stepStatus(call, turn)).toBe("unknown");
      }
      expect(stepDetail(call)).toEqual({ output: "ChatGPT 도구 호출 요청입니다. 실행 여부와 결과는 확인되지 않았습니다.", error: null });
    }
  });

  it("shows a Tunnel advisory result as a reference while the request stays unverified (plan 37 D1 A)", () => {
    const call = (observation: unknown, fields: Record<string, unknown> = {}) => item({ type: "mcpToolCall", id: "c",
      server: "Akra Tunnel", tool: "exec_command", status: "inProgress", arguments: {}, result: null, error: null,
      durationMs: null, akraExecution: "chatgptExecutionUnverified", akraObservation: observation, ...fields }) as StepItem;
    const failed = call({ trust: "localAdvisory", outcome: "process_failed", exitCode: 2, durationMs: 3200 });
    expect(advisoryResult(failed)).toEqual({ label: "실패", exitCode: 2, durationMs: 3200 });
    expect(stepStatus(failed, "completed")).toBe("unknown");
    expect(stepDetail(failed).output).toBe("ChatGPT 도구 호출 요청입니다. 실행 여부와 결과는 확인되지 않았습니다.\n"
      + "Tunnel 기록 (참고용, 검증 안 됨): 실패 · 종료 코드 2 · " + formatDuration(3200));
    for (const ignored of [
      call({ trust: "verified", outcome: "ok" }), call({ trust: "localAdvisory", outcome: "toString" }),
      call({ trust: "localAdvisory" }), call("ok"), call(null),
      call({ trust: "localAdvisory", outcome: "ok" }, { akraExecution: undefined }),
    ]) expect(advisoryResult(ignored)).toBeNull();
  });

  it("keeps completed dynamic tools with an unsuccessful result out of the success state", () => {
    const dynamic = (success: boolean | null) => item({ type: "dynamicToolCall", id: "d", tool: "run", status: "completed", success, contentItems: [] }) as StepItem;
    expect(stepStatus(dynamic(false), "completed")).toBe("failed");
    expect(stepStatus(dynamic(true), "completed")).toBe("ok");
    expect(stepStatus(dynamic(null), "completed")).toBe("ok");
  });

  it("preserves the full web search target in the expandable detail", () => {
    const query = "query ".repeat(40);
    const url = "https://example.com/" + "segment/".repeat(30) + "?page=last";
    for (const action of [{ type: "search", query, queries: null }, { type: "openPage", url }, { type: "findInPage", url, pattern: "needle" }]) {
      const web = item({ type: "webSearch", id: "w", query, action, results: null }) as StepItem;
      expect(stepSummary(web)).toHaveLength(121);
      expect(stepDetail(web)).toEqual({ output: stepLabel(web), error: null });
    }
  });

  it("keeps long text and secret values out of the card summary (#2378)", () => {
    const summary = (text: string) => stepSummary(command("c", { command: text }));
    expect(summary("API_TOKEN=abc123 npm run deploy")).toBe("API_TOKEN=*** npm run deploy");
    expect(summary(`curl -H "Authorization: Bearer abc123" --password 'p w' https://example.com`)).not.toMatch(/abc123|p w/);
    expect(summary("echo one\necho two")).toBe("echo one");
    expect(summary("x".repeat(500))).toHaveLength(121);
    expect(summary("npm test")).toBe("npm test");
  });

  it("keeps the stored output and error for the open card (#2378)", () => {
    expect(stepDetail(command("c", { aggregatedOutput: "1 failed", exitCode: 1 }))).toEqual({ command: "npm test", output: "1 failed", error: "종료 코드 1" });
    expect(stepDetail(command("c", { exitCode: 0 }))).toEqual({ command: "npm test", output: null, error: null });
    const mcp = item({ type: "mcpToolCall", id: "m", server: "notion", tool: "search", status: "failed", result: null, error: { message: "timeout" } }) as StepItem;
    expect(stepDetail(mcp)).toEqual({ output: null, error: "timeout" });
    expect(stepDetail(item({ type: "fileChange", id: "f", changes: [], status: "completed" }) as StepItem)).toEqual({ output: null, error: null });
  });

  it("writes durations with the two largest units", () => {
    expect([400, 12_300, 134_000, 3_599_000, 3_600_000, 86_399_000, 4_239_913_000].map(formatDuration))
      .toEqual(["0.4초", "12초", "2분 14초", "59분 59초", "1시간 0분", "23시간 59분", "49일 1시간"]);
  });
});

describe("thread marks", () => {
  const thread = (id: string, fields: Partial<WorkspaceThread> = {}): WorkspaceThread => ({ id, title: id, updatedAt: 0, branch: null, failed: false, ...fields });
  const approval = (threadId: string) => ({ threadId, kind: "command" }) as PendingApproval;

  it("puts approval before running, failed and unread", () => {
    const all = { activeThreadIds: ["t"], unreadThreadIds: ["t"], pendingApprovals: [approval("t")] };
    expect(threadMark(thread("t", { failed: true }), all)).toBe("approval");
    expect(threadMark(thread("t", { failed: true }), { ...all, pendingApprovals: [] })).toBe("running");
    expect(threadMark(thread("t", { failed: true }), { activeThreadIds: [], unreadThreadIds: ["t"], pendingApprovals: [] })).toBe("failed");
    expect(threadMark(thread("t"), { activeThreadIds: [], unreadThreadIds: ["t"], pendingApprovals: [] })).toBe("unread");
    expect(threadMark(thread("t"), { activeThreadIds: [], unreadThreadIds: [], pendingApprovals: [] })).toBe("idle");
  });

  it("lists threads of every folder, newest first", () => {
    const folders = [
      { cwd: "/a", threads: [thread("old", { updatedAt: 1 })] },
      { cwd: "/b", threads: [thread("new", { updatedAt: 9 })] },
    ];
    expect(allThreads(folders).map((listed) => [listed.id, listed.cwd])).toEqual([["new", "/b"], ["old", "/a"]]);
  });

  it("writes the age from seconds", () => {
    const now = 1_000_000_000;
    const age = (secondsAgo: number) => relativeAge(now / 1000 - secondsAgo, now);
    expect([age(5), age(180), age(7200), age(3 * 86_400)]).toEqual(["방금", "3분", "2시간", "3일"]);
    expect([0, 59, 60].map((secondsAgo) => isJustNow(now / 1000 - secondsAgo, now))).toEqual([true, true, false]);
  });
});

describe("unread threads", () => {
  beforeEach(() => useDesktopStore.setState({ activeThreadIds: [], unreadThreadIds: [], openThreadId: null, threadVisible: true, folders: [] }));

  it("marks a thread unread when its turn ends while it is not open, and clears it on open", () => {
    const store = useDesktopStore.getState();
    store.setThreadActive("t1", true);
    store.setThreadActive("t1", false);
    expect(useDesktopStore.getState().unreadThreadIds).toEqual(["t1"]);
    store.setOpenThread("t1");
    expect(useDesktopStore.getState().unreadThreadIds).toEqual([]);
  });

  it("preserves unread state across duplicate inactive notifications and a new turn", () => {
    const store = useDesktopStore.getState();
    store.setThreadActive("t1", true);
    store.setThreadActive("t1", false);
    expect(useDesktopStore.getState().unreadThreadIds).toEqual(["t1"]);

    store.setThreadActive("t1", false);
    store.setThreadActive("t1", true);
    store.setThreadActive("t1", false);
    expect(useDesktopStore.getState().unreadThreadIds).toEqual(["t1"]);

    store.setOpenThread("t1");
    expect(useDesktopStore.getState().unreadThreadIds).toEqual([]);
  });

  it("does not mark the open thread or a thread that was not running", () => {
    const store = useDesktopStore.getState();
    store.setOpenThread("t1");
    store.setThreadActive("t1", true);
    store.setThreadActive("t1", false);
    store.setThreadActive("t2", false);
    expect(useDesktopStore.getState().unreadThreadIds).toEqual([]);
  });
});

describe("a thread that another app runs", () => {
  it("is running in every list, blocks its folder and its archive, and says where", async () => {
    useDesktopStore.setState({ activeThreadIds: [], elsewhereThreadIds: [], unreadThreadIds: [], openThreadId: null, transcript: null,
      folders: [{ cwd: "/w", threads: [{ id: "a", title: "a", updatedAt: 1 } as never] }] });
    const store = useDesktopStore.getState();
    expect(await turnInWorktree("/w", [{ path: "/w" }])).toBe(false);
    store.setElsewhere("a", true);
    store.setElsewhere("b", false);
    const state = useDesktopStore.getState();
    expect(attentionThreads(state.folders, state, [])).toMatchObject([{ mark: "running", group: "working", reason: "다른 앱에서 작업 중" }]);
    expect(await turnInWorktree("/w", [{ path: "/w" }])).toBe(true);
    expect(archiveBlocked("a", state)).toBe(true);
    store.setElsewhere("a", true);
    expect(useDesktopStore.getState().elsewhereThreadIds).toBe(state.elsewhereThreadIds);
    store.setElsewhere("a", false);
    expect(useDesktopStore.getState().elsewhereThreadIds).toEqual([]);
  });

  it("goes to the front with the time when its turn ended", () => {
    const thread = (id: string, updatedAt: number) => ({ id, title: id, updatedAt }) as never;
    useDesktopStore.setState({ elsewhereThreadIds: ["long"], folders: [{ cwd: "/w", threads: [thread("short", 500), thread("long", 100)] }] });
    const times = () => useDesktopStore.getState().folders[0]?.threads.map(({ id, updatedAt }) => [id, updatedAt]);
    useDesktopStore.getState().setElsewhere("long", false, 900);
    expect([times(), useDesktopStore.getState().elsewhereThreadIds]).toEqual([[["long", 900], ["short", 500]], []]);
    const before = useDesktopStore.getState().folders;
    useDesktopStore.getState().setElsewhere("long", false, 900);
    expect(useDesktopStore.getState().folders).toBe(before); // 같은 답이면 다시 그리지 않는다.
  });
});

describe("unread marks from the read state of Codex", () => {
  beforeEach(() => useDesktopStore.setState({ activeThreadIds: [], unreadThreadIds: [], receiptUnreadIds: [], openThreadId: null, threadVisible: true, folders: [] }));
  const unread = () => useDesktopStore.getState().unreadThreadIds;

  it("clears the marks that Codex has too, and keeps the others", () => {
    const store = useDesktopStore.getState();
    store.syncUnread(["a", "b", "c"], []);
    store.markThreadUnread("b"); // 사용자가 그 위에 직접 표시했다.
    store.setThreadActive("c", true);
    store.setThreadActive("c", false);
    store.markThreadUnread("d");
    store.syncUnread(["d"], []); // 사용자의 표시가 Codex 에도 적혔다. 이제 그쪽에서 읽으면 지운다.
    store.setThreadActive("d", true);
    store.setThreadActive("d", false);
    store.setThreadActive("e", true);
    store.setThreadActive("e", false); // 이 창에서 끝난 답을 다른 앱에서 읽었다.
    expect(unread()).toEqual(["a", "b", "c", "d", "e"]);
    store.syncUnread([], ["a", "b", "c", "d", "e"]);
    expect(unread()).toEqual(["b"]);
  });

  it("does not mark the conversation on the screen, and opening clears every mark", () => {
    const store = useDesktopStore.getState();
    store.setOpenThread("a");
    store.syncUnread(["a", "b"], []);
    expect(unread()).toEqual(["b"]);
    store.setOpenThread("b");
    expect(unread()).toEqual([]);
    expect(useDesktopStore.getState().showAnswer).toBe(true);
  });
});

describe("store values the review fixes added", () => {
  beforeEach(() => useDesktopStore.setState({ activeThreadIds: [], unreadThreadIds: [], openThreadId: null, threadVisible: true, folders: [] }));

  it("marks the open thread unread when its turn ends while another view is on screen", () => {
    const store = useDesktopStore.getState();
    store.setOpenThread("t1");
    useDesktopStore.setState({ threadVisible: false });
    store.setThreadActive("t1", true);
    store.setThreadActive("t1", false);
    expect(useDesktopStore.getState().unreadThreadIds).toEqual(["t1"]);
  });

  it("puts a thread first when its turn starts or ends, and keeps the time of its title", () => {
    const thread = (id: string, updatedAt: number) => ({ id, title: id, updatedAt, branch: null, failed: false });
    const listed = [{ cwd: "/new", threads: [thread("t1", 30)] }, { cwd: "/old", threads: [thread("t2", 20), thread("t3", 10)] }];
    useDesktopStore.setState({ folders: listed });
    const store = useDesktopStore.getState();
    store.setThreadActive("t3", false);
    expect(useDesktopStore.getState().folders).toBe(listed);
    store.setThreadActive("t3", true);
    const [first] = useDesktopStore.getState().folders;
    expect([first?.cwd, first?.threads[0]?.id, first?.threads[0]?.titleAt]).toEqual(["/old", "t3", 10]);
    expect(first?.threads[0]?.updatedAt).toBeGreaterThan(30);
    store.mergeFolders([{ cwd: "/new", threads: [{ ...thread("t1", 9_999_999_999), title: "later title" }] }]);
    expect(useDesktopStore.getState().folders[0]?.threads[0]).toMatchObject({ id: "t1", title: "t1", updatedAt: 9_999_999_999, titleAt: 30 });
  });

  it("follows the failed state of a thread from status changes", () => {
    const thread = { id: "t1", title: "t", updatedAt: 0, branch: null, failed: false };
    useDesktopStore.setState({ folders: [{ cwd: "/w", threads: [thread] }] });
    const store = useDesktopStore.getState();
    store.setThreadFailed("t1", true);
    expect(useDesktopStore.getState().folders[0]?.threads[0]?.failed).toBe(true);
    const failedFolders = useDesktopStore.getState().folders;
    store.setThreadFailed("t1", true);
    expect(useDesktopStore.getState().folders).toBe(failedFolders);
    store.setThreadFailed("t1", false);
    expect(useDesktopStore.getState().folders[0]?.threads[0]?.failed).toBe(false);
  });
});

describe("plan and token usage notifications", () => {
  const transcript: Transcript = {
    threadId: "th",
    title: "t",
    cwd: "/w",
    status: null,
    olderTurnsCursor: null,
    tokenUsage: null,
    turns: [{ id: "tu", status: "inProgress", errorMessage: null, items: [], diff: null, plan: null, startedAt: null, durationMs: null }],
  };

  it("keeps the latest plan on its turn", () => {
    const plan = [{ step: "읽는다", status: "completed" }, { step: "고친다", status: "inProgress" }];
    const updated = applyNotification(transcript, { method: "turn/plan/updated", params: { threadId: "th", turnId: "tu", explanation: null, plan } });
    expect(updated.turns[0]?.plan).toEqual(plan);
  });

  it("computes the context share from the last request", () => {
    expect(contextPercent(transcript)).toBeNull();
    const usage = (modelContextWindow: number | null) => ({ total: { totalTokens: 900_000 }, last: { totalTokens: 50_000 }, modelContextWindow });
    const withUsage = (window: number | null) => applyNotification(transcript, { method: "thread/tokenUsage/updated", params: { threadId: "th", turnId: "tu", tokenUsage: usage(window) } });
    expect(contextPercent(withUsage(200_000))).toBe(25);
    expect(contextPercent(withUsage(null))).toBeNull();
  });
});
