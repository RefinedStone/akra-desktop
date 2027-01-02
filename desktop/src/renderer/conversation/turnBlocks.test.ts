import { describe, expect, it } from "vitest";

import type { ThreadItem } from "../../shared/protocol/generated/v2/ThreadItem";
import { activitySummary, answerText, foldsWork, groupWork, seenPictures, shownAgentText, type StepItem, stepLabel, stepPage, stepPictures, stepDetail, stepStatus, stepSummary, type TurnBlock, turnBlocks } from "./turnBlocks";

const say = (id: string, phase: string | null) => ({ type: "agentMessage", id, text: id, phase }) as unknown as ThreadItem;
const run = (id: string) => ({ type: "commandExecution", id, command: "ls", status: "completed", commandActions: [] }) as unknown as ThreadItem;
const user = (id: string) => ({ type: "userMessage", id, content: [{ type: "text", text: id }] }) as unknown as ThreadItem;
const other = (type: string) => ({ type, id: type }) as unknown as ThreadItem;
/** 묶음은 안의 덩어리 종류로, 나머지는 id 로 적는다. */
const shown = (items: ThreadItem[]) =>
  groupWork(turnBlocks(items)).map((block) => (block.type === "work" ? block.blocks.map((each) => each.type) : block.id));

describe("thoughts", () => {
  const think = (id: string, ...summary: string[]) => ({ type: "reasoning", id, summary, content: [] }) as unknown as ThreadItem;
  const run = (id: string) => ({ type: "commandExecution", id, command: "npm test", commandActions: [], status: "completed" }) as unknown as ThreadItem;
  const texts = (...items: ThreadItem[]) => turnBlocks(items).map((block) => block.type === "reasoning" ? block.text : block.type === "activity" ? block.steps.length : block.type);

  it("shows the title without its marks, also while it is written", () => {
    expect(texts(think("a", "**Reading the tests**\n\nFirst the **old** ones.", "**Then the code**"))).toEqual(["Reading the tests\nFirst the **old** ones.\nThen the code"]);
    expect([["**"], ["**Rea"], ["**Reading*"], ["**Reading**\n\n"], [""], []].map((summary) => texts(think("a", ...summary)))).toEqual([[], ["Rea"], ["Reading"], ["Reading"], [], []]);
  });

  it("does not repeat the thought before it, and does not split the steps for it", () => {
    expect(texts(think("a", "**Run tests**"), run("1"), think("b", "**Run**"), run("2"), think("c", "**Run tests**"), run("3"))).toEqual(["Run tests", 3]);
  });
});

describe("groupWork", () => {
  it("puts the work before the answer in one group", () => {
    expect(shown([user("ask"), say("c1", "commentary"), run("r1"), run("r2"), other("contextCompaction"), say("c2", "commentary"), say("answer", "final_answer")]))
      .toEqual(["ask", ["agent", "activity", "other", "agent"], "answer"]);
  });

  it("keeps what the person sent and what the model did not mark as commentary", () => {
    expect(shown([user("ask"), say("c1", "commentary"), run("r1"), user("steer"), run("r2"), say("c2", "commentary"), say("unmarked", null), other("imageGeneration"), run("r3"), say("answer", "final_answer")]))
      .toEqual(["ask", ["agent", "activity"], "steer", ["activity", "agent"], "unmarked", "imageGeneration", ["activity"], "answer"]);
  });

  it("keeps the images that the model looked at in one activity, and the images that it made side by side", () => {
    const look = (id: string) => ({ type: "imageView", id, path: `C:\\shots\\${id}.png` }) as unknown as ThreadItem;
    const make = (id: string) => ({ type: "imageGeneration", id, status: "completed", result: "", failure: null }) as unknown as ThreadItem;
    const blocks = turnBlocks([run("r1"), look("a"), look("b"), run("r2"), make("m1"), { type: "reasoning", id: "t", summary: [] } as unknown as ThreadItem, make("m2")]);
    expect(blocks.map((block) => block.type)).toEqual(["activity", "pictures"]);
    const [activity, pictures] = blocks as [Extract<TurnBlock, { type: "activity" }>, Extract<TurnBlock, { type: "pictures" }>];
    expect(activitySummary(activity.steps)).toBe("명령 2개 실행 · 그림 2개 봄");
    expect(stepSummary(activity.steps[1]!)).toBe("a.png");
    expect(pictures.items).toHaveLength(2);
  });

  it("gathers the pictures that a finished turn made one by one, but not across an answer", () => {
    const make = (id: string) => ({ type: "imageGeneration", id }) as unknown as ThreadItem;
    const blocks = turnBlocks([run("r1"), make("m1"), run("r2"), say("c", "commentary"), make("m2"), make("m3"), run("r3"), say("answer", "final_answer"), make("m4")]);
    const kinds = (gather: boolean) => groupWork(blocks, gather).map((block) => (block.type === "work" ? block.blocks.length : block.type === "pictures" ? block.items.map((item) => item.id).join() : block.type));
    expect(kinds(false)).toEqual([1, "m1", 2, "m2,m3", 1, "agent", "m4"]);
    expect(kinds(true)).toEqual([4, "m1,m2,m3", "agent", "m4"]);
    expect(groupWork(turnBlocks([make("m1"), run("r1"), make("m2")]), true).map((block) => block.id), "the work comes first").toEqual(["work:r1", "m1"]);
    expect(kinds(false), "the blocks of the turn do not change").toEqual([1, "m1", 2, "m2,m3", 1, "agent", "m4"]);
  });

  it("does not split the work at a wait, a sub-agent, or the end of a browser task", () => {
    const steps = [run("r1"), { type: "sleep", id: "s", durationMs: 45_000 }, { type: "subAgentActivity", id: "g", kind: "completed", agentPath: "/root/explorer", agentThreadId: "t" },
      { type: "functionCallOutput", id: "f", name: "lookup", namespace: "docs", output: "found" }, run("r2")] as unknown as ThreadItem[];
    const browser = { type: "agentMessage", id: "b", phase: "commentary", text: '::browser-complete{title="주문 확인"}' } as unknown as ThreadItem;
    const blocks = turnBlocks([...steps, browser]);
    expect(groupWork(blocks).map((block) => block.type)).toEqual(["work"]);
    expect(blocks.map((block) => block.type)).toEqual(["activity", "agent"]);
    expect(blocks[1]).toMatchObject({ text: "브라우저 작업을 마쳤습니다 · 주문 확인" });
    const [activity] = blocks as [Extract<TurnBlock, { type: "activity" }>];
    expect(activitySummary(activity.steps)).toBe("명령 2개 실행 · 도구 1회 · 하위 작업 1회 · 기다림 1회");
    expect(activity.steps.map(stepSummary)).toEqual(["ls", "45초", "explorer · 끝남", "docs.lookup", "ls"]);
    expect(activity.steps.map((step) => stepStatus(step, "completed"))).toEqual(["ok", "ok", "ok", "ok", "ok"]);
    const calls = ["wait", "sendMessage"].map((tool) => ({ type: "collabAgentToolCall", id: tool, tool, status: "completed" }) as unknown as StepItem);
    expect(calls.map(stepSummary)).toEqual(["하위 작업의 답", "지시함"]);
    expect(activitySummary(calls)).toBe("하위 작업 1회 · 기다림 1회");
    const inside = '설명 ::browser-complete{title="a"}';
    expect(shownAgentText(inside, [])).toBe(inside);
  });
});

describe("steps of a Claude conversation", () => {
  it("says what each tool did, not only the name of the tool", () => {
    const tool = (name: string, input: unknown) => ({ type: "dynamicToolCall", id: name, tool: name, arguments: input, status: "completed", success: true }) as unknown as ThreadItem;
    const steps = turnBlocks([
      { ...run("c"), akraTitle: "Run the unit tests" } as unknown as ThreadItem, tool("Read", { file_path: "C:\\work\\src\\main.rs", limit: 20 }), tool("Grep", { pattern: "fn main", path: "/work/src", output_mode: "content" }),
      tool("Agent", { description: "Find callers", prompt: "long text" }), tool("Skill", { skill: "review" }), tool("TaskStop", { task_id: "t1" }),
    ]).flatMap((block) => (block.type === "activity" ? block.steps : []));
    expect(steps.map(stepSummary)).toEqual(["Run the unit tests", "src/main.rs", "fn main · work/src", "Find callers", "Skill · review", "TaskStop"]);
    expect(activitySummary(steps)).toBe("파일 1개 읽음 · 검색 1회 · 명령 1개 실행 · 도구 2회 · 하위 작업 1회");
    expect(steps.slice(1).map((step) => stepDetail(step).request)).toEqual([undefined, undefined, "long text", undefined, undefined]);
  });

  it("says which command was stopped, and shows the words of a result, not its data", () => {
    const tool = (name: string, result: unknown, fields = {}) => ({ type: "dynamicToolCall", id: name, tool: name, arguments: { task_id: "t1" }, status: "completed", success: true,
      contentItems: [{ type: "inputText", text: typeof result === "string" ? result : JSON.stringify(result) }], ...fields }) as unknown as StepItem;
    const command = `cd /w/app && npm run dev ${"-- --verbose ".repeat(9)}`;
    for (const said of [` (${command})`, ` (${command.slice(0, 60)}…)`, ""]) {
      const stop = tool("TaskStop", { message: `Successfully stopped task: t1${said}`, task_id: "t1", command });
      expect(stepSummary(stop)).toContain("TaskStop · npm run dev");
      expect(stepDetail(stop)).toMatchObject({ request: command, output: "Successfully stopped task: t1" });
    }
    expect(stepDetail(tool("TaskStop", "No task found", { status: "failed", success: false }))).toMatchObject({ output: "No task found" });
    expect(stepSummary(tool("TaskStop", "", { status: "inProgress", success: null, contentItems: null }))).toBe("TaskStop");
    expect(stepDetail(tool("SendMessage", { success: true, message: "Message sent" })).output).toBe("Message sent");
    for (const result of ["No task found with ID: t1", "null", "[1]", '{"message":3}']) expect([stepSummary(tool("TaskStop", result)), stepDetail(tool("TaskStop", result)).output]).toEqual(["TaskStop", result]);
    const other = { message: "a", id: 1 };
    for (const step of [tool("mcp__jira__get", other), tool("SendMessage", other, { namespace: "codex_app" })]) expect(stepDetail(step).output).toBe(JSON.stringify(other));
  });

  it("shows what Claude asked and the answers of the person outside the work", () => {
    const ask = (questions: string[], result?: string) => ({ type: "dynamicToolCall", id: "q", namespace: null, tool: "AskUserQuestion", status: "completed",
      arguments: { questions: questions.map((question) => ({ question, header: "h", options: [] })) }, contentItems: result === undefined ? null : [{ type: "inputText", text: result }] }) as unknown as ThreadItem;
    const answers = (item: ThreadItem) => groupWork(turnBlocks([run("r1"), item, run("r2")])).map((block) => block.type === "asked" ? [...block.questions, ...(block.unread ? [block.unread] : [])] : block.type);
    expect(answers(ask(["Which?", "When?"], 'Your questions have been answered: "Which?"="the "old" one, "A"", "When?"="Now. Go". You can now continue.')))
      .toEqual(["work", [{ question: "Which?", answer: 'the "old" one, "A"' }, { question: "When?", answer: "Now. Go" }], "work"]);
    expect(answers(ask(["Which?"], "The user doesn't want to proceed."))).toEqual(["work", [{ question: "Which?", answer: null }, "The user doesn't want to proceed."], "work"]);
    expect(answers(ask(["Which?", "When?"], 'Answered: "Which?"="A". Then.'))).toEqual(["work", [{ question: "Which?", answer: "A" }, { question: "When?", answer: null }, 'Answered: "Which?"="A". Then.'], "work"]);
    expect(answers(ask(["Which?"]))).toEqual(["work", [{ question: "Which?", answer: null }], "work"]);
    expect(answers(ask([], "text"))).toEqual(["work"]);
  });
});

describe("foldsWork", () => {
  it("does not hide work when no answer is marked or the turn did not complete", () => {
    const marked = [user("ask"), run("r1"), say("answer", "final_answer")];
    expect(foldsWork({ status: "completed", items: marked })).toBe(true);
    expect(foldsWork({ status: "failed", items: marked })).toBe(false);
    expect(foldsWork({ status: "inProgress", items: marked })).toBe(false);
    expect(foldsWork({ status: "completed", items: [user("ask"), run("r1"), say("answer", null)] })).toBe(false);
  });
});

describe("tool calls", () => {
  const call = (fields: object) => ({ type: "mcpToolCall", id: "t", server: "cua_repl", tool: "js", status: "completed", arguments: {}, appContext: null, result: null, error: null, ...fields }) as unknown as StepItem;

  it("names a call by its title or its app, and keeps the exact name of the others", () => {
    expect(stepLabel(call({ arguments: { title: " 주문 화면 열기 ", code: "open()" } }))).toBe("주문 화면 열기");
    expect(stepLabel(call({ arguments: { title: " ", code: "open()" } }))).toBe("cua_repl.js");
    expect(stepLabel(call({ server: "tracker", tool: "create_issue", arguments: { title: "새 이슈" } }))).toBe("tracker.create_issue · 새 이슈");
    expect(stepLabel(call({ server: "codex_apps", tool: "github.fetch_issue", appContext: { appName: "GitHub", actionName: null } }))).toBe("GitHub · github.fetch_issue");
    expect(stepLabel(call({ appContext: undefined }))).toBe("cua_repl.js");
    expect(stepLabel(call({ akraExecution: "chatgptExecutionUnverified", appContext: { appName: "GitHub", actionName: "a" }, arguments: { title: "x", code: "y" } }))).toBe("cua_repl.js");
  });

  it("says what a call worked on, and never the whole content", () => {
    const app = (tool: string, args: unknown) => stepLabel(call({ server: "codex_apps", tool, arguments: args }));
    expect(app("tunnel_win.write_file", { path: "C:\\work\\src\\a.ts", content: "x", mode: "w" })).toBe("tunnel_win.write_file · src/a.ts");
    expect(app("tunnel_win.exec_command", { cmd: "$ErrorActionPreference='Stop'; npm test", workdir: "C:\\work" })).toBe("tunnel_win.exec_command · npm test");
    expect(app("github.merge_pull_request", { repository_full_name: "o/r", pr_number: 12, merge_method: "squash" })).toBe("github.merge_pull_request · #12");
    expect(app("sound.generate_audio", { seconds: 3, caption: { a: 1 } })).toBe("sound.generate_audio");
    expect(stepLabel(call({ server: "codex_app", tool: "update_up_next", arguments: { status: "리뷰 답을 기다림", history_summary: "긴 요약" } }))).toBe("codex_app.update_up_next · 리뷰 답을 기다림");
    expect(stepLabel({ type: "dynamicToolCall", id: "d", namespace: "codex_app", tool: "attach_pull_request", arguments: { url: "https://github.com/o/r/pull/1" }, status: "completed", success: true, contentItems: null, durationMs: null } as unknown as StepItem))
      .toBe("codex_app.attach_pull_request · https://github.com/o/r/pull/1");
    expect(app("jira.create", { description: "본문의 글", summary: "결제 오류" })).toBe("jira.create · 결제 오류");
    for (const args of [{ description: "본문의 글" }, { summary: "본문의\n글", body: "본문" }]) expect(app("jira.edit", args)).toBe("jira.edit");
    const claude = (tool: string, args: unknown) => stepLabel({ type: "dynamicToolCall", id: "c", namespace: null, tool, arguments: args, status: "completed", success: true, contentItems: null, durationMs: null } as unknown as StepItem);
    expect(claude("Agent", { name: "helper", description: "시험을 찾기", prompt: "긴 부탁" })).toContain("시험을 찾기");
    for (const args of [null, "text", ["a"], { path: 3 }, { query: " " }]) expect(app("docs.search", args)).toBe("docs.search");
  });

  it("takes only pictures that the window can draw", () => {
    const content = [{ type: "text", text: "a" }, { type: "image", data: "AA==", mimeType: "image/png" }, { type: "image", data: "AA==", mimeType: "image/svg+xml" }, null];
    expect(stepPictures(call({ result: { content } }))).toEqual(["data:image/png;base64,AA=="]);
    expect(stepPictures(call({ akraExecution: "chatgptExecutionUnverified", result: { content } }))).toEqual([]);
    expect(stepPictures(call({}))).toEqual([]);
  });

  const screenshot = { pageUrl: "https://a.example/orders", tabId: "1", url: "data:image/jpeg;base64,AA==" };
  const meta = { "codex/toolSurface": { kind: "browserUse", screenshot } };
  const packed = (content: unknown[], fields = {}) => ({ content: [{ type: "text", text: JSON.stringify({ content, isError: false, _meta: meta }) }], ...fields });

  it("lists the pictures that the model saw in their order, and each file once", () => {
    const view = (id: string, path: string) => ({ type: "imageView", id, path }) as unknown as StepItem;
    const page = call({ id: "p", result: { content: [{ type: "text", text: "a" }], _meta: meta } });
    const drawn = call({ id: "d", result: { content: [{ type: "image", data: "AA==", mimeType: "image/png" }] } });
    const pictures = seenPictures([view("1", "C:\\out\\a.png"), page, call({ id: "none" }), view("2", "/out/b.png"), view("3", "C:\\out\\a.png"), drawn]);
    expect(pictures.map((picture) => [picture.id, "path" in picture ? picture.path : picture.url])).toEqual([
      ["1", "C:\\out\\a.png"], ["p", screenshot.url], ["2", "/out/b.png"], ["d:0", "data:image/png;base64,AA=="],
    ]);
    expect(pictures.slice(0, 3).map((picture) => picture.name)).toEqual(["a.png", screenshot.pageUrl, "b.png"]);
  });

  it("opens a result that is packed into one text, with its pictures and the page of the browser", () => {
    const step = call({ result: packed([{ type: "text", text: "주문 \"12\"개" }, { type: "image", data: "AA==", mimeType: "image/png" }]) });
    expect(stepDetail(step).output).toBe('주문 "12"개');
    expect(stepPictures(step)).toEqual(["data:image/png;base64,AA=="]);
    expect(stepPage(step)).toEqual({ url: screenshot.pageUrl, picture: screenshot.url });
    expect(stepPage(call({ result: { content: [{ type: "text", text: "a" }], _meta: meta } }))?.url).toBe(screenshot.pageUrl);
    expect(stepPage(call({ akraExecution: "chatgptExecutionUnverified", result: packed([{ type: "text", text: "a" }]) }))).toBeNull();
    const broken = call({ result: packed([{ type: "image", data: "AA…9 chars truncated…AA", mimeType: "image/png" }]) });
    expect([stepPictures(broken), stepPage(broken)?.url]).toEqual([[], screenshot.pageUrl]);
    for (const content of [[], [{ type: "text", text: "a" }, { type: "resource_link", uri: "file:///a" }]]) {
      const raw = packed(content);
      expect(stepDetail(call({ result: raw })).output).toBe(raw.content[0]!.text);
    }
    for (const url of ["data:image/jpeg;base64,AA…9 chars truncated…AA", "https://a.example/x.png", "data:text/html,x", 3, undefined]) expect(stepPage(call({ result: { content: [], _meta: { "codex/toolSurface": { screenshot: { url } } } } }))).toBeNull();
    for (const text of ['{"content":[broken', '{"content":"a"}', '{ "a": 1 }']) expect(stepDetail(call({ result: { content: [{ type: "text", text }] } })).output).toBe(text);
  });

  it("shows what is left of a packed result that Codex cut in the middle", () => {
    const cut = (text: string) => stepDetail(call({ result: { content: [{ type: "text", text }] } })).output;
    const note = "… 결과가 커서 일부가 기록에 남지 않았습니다.";
    expect(cut('{"content":[{"type":"text","text":"a\\nb"},{"type":"text","text":"c \\ud5…99 chars truncated…AAAA"}}')).toBe(`a\nb\nc \n${note}`);
    expect(cut('{"content":[{"type":"text","text":"a"}],"_meta":{"x":"AA…99 chars truncated…')).toBe(`a\n${note}`);
    expect(cut(`{"content":[{"type":"text","text":"…99 chars truncated…${"!".repeat(100_000)}`)).toBe(note);
    expect(cut('{"content":[{"type":"image","data":"AA…99 chars truncated…AA"}')).toBe(note);
  });
});

describe("answerText", () => {
  it("leaves out commentary, but not when there is nothing else", () => {
    expect(answerText([say("c1", "commentary"), run("r1"), say("partial", "partial_answer"), say("answer", "final_answer")])).toBe("partial\n\nanswer");
    expect(answerText([say("c1", "commentary"), say("c2", "commentary")])).toBe("c1\n\nc2");
    expect(answerText([say("a", null), say("b", null)])).toBe("a\n\nb");
    // 계획 모드의 답은 계획이다. 앞의 글은 일하는 동안 쓴 것이다.
    const plan = { type: "plan", id: "p", text: "# 계획" } as ThreadItem;
    expect(answerText([say("c1", "commentary"), plan])).toBe("# 계획");
    expect(foldsWork({ status: "completed", items: [say("c1", "commentary"), run("r1"), plan] })).toBe(true);
    // 글이 오지 않은 계획은 답이 아니다.
    const empty = { type: "plan", id: "e", text: " " } as ThreadItem;
    expect(answerText([empty, empty])).toBe("");
    expect(answerText([say("c1", "commentary"), empty])).toBe(answerText([say("c1", "commentary")]));
    expect(foldsWork({ status: "completed", items: [say("c1", "commentary"), run("r1"), empty] })).toBe(false);
    expect(turnBlocks([plan])).toEqual([{ type: "agent", id: "p", text: "# 계획", plan: true }]);
  });
});
