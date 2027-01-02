// 턴의 아이템을 화면 덩어리로 묶는다. 이어진 도구 호출(명령, 파일 변경, MCP 도구, 웹 검색)은 작업 묶음 하나가 된다. 순수 함수이다.
import { hostText } from "../session/hostText";
import { shownUserText } from "../../shared/agentAnswer";
import { HEARTBEAT_LABEL, pastedTexts, requestFiles } from "../../shared/appRequest";
import { t } from "../../shared/i18n";
import type { ThreadItem } from "../../shared/protocol/generated/v2/ThreadItem";
import type { TurnStatus } from "../../shared/protocol/generated/v2/TurnStatus";
import { isAskItem } from "./agentAsk";
import { viewFromItem } from "./agentView";
import { commandScript, commandTitle, foundNothing } from "./commandText";
import { lineSpan, parseFileMessage } from "./fileAttachment";
import { heartbeatRequest, withoutHeartbeat } from "./heartbeat";
import { viewingLabel } from "./viewingLabel";

const STEP_TYPES = ["commandExecution", "fileChange", "mcpToolCall", "dynamicToolCall", "collabAgentToolCall", "webSearch", "imageView", "sleep", "subAgentActivity", "functionCallOutput"] as const;
export type StepItem = Extract<ThreadItem, { type: (typeof STEP_TYPES)[number] }>;
export type GeneratedImageItem = Extract<ThreadItem, { type: "imageGeneration" }>;
type ClaudeToolItem = Extract<ThreadItem, { type: "dynamicToolCall" }>;
/** 답이 없으면 아직 답하지 않았거나 답을 거절했다. */
export type AskedQuestion = { question: string; answer: string | null };
export type StepKind = "read" | "search" | "edit" | "command" | "tool" | "web" | "image" | "wait" | "agent";
/** `unknown` 은 끝을 받지 못한 실행이다. 완료로 보지 않는다 (#2378). */
export type StepStatus = "running" | "ok" | "failed" | "interrupted" | "unknown";

/** 사용자 메시지에 글과 함께 보낸 것이다. 창이 그릴 수 있는 이미지는 `image` 이고, 붙여넣은 글은 `pasted` 이고, 다른 것은 이름만 보인다. */
export type UserAttachment = { image: string } | { pasted: string } | { label: string; detail?: string; note?: string };

export type TurnBlock =
  | { type: "user"; id: string; text: string; attachments: readonly UserAttachment[] }
  | { type: "reasoning"; id: string; text: string }
  | { type: "activity"; id: string; steps: StepItem[] }
  /** `approvals`: what the ChatGPT PoC host did with this turn's tool approval cards (plan 37 C3). */
  | { type: "agent"; id: string; text: string; approvals?: string[]; /** 일하는 동안 쓴 글이다. 답이 아니다. */ commentary?: true; /** 계획 모드의 답이다. */ plan?: true }
  /** 모델이 폼으로 물은 도구 호출이다 (plan 36 §5.7). 작업 묶음에 넣지 않고 카드로 그린다. */
  | { type: "ask"; id: string; item: Extract<ThreadItem, { type: "mcpToolCall" }> }
  /** Claude Code 가 터미널에서 물은 것과 사람이 고른 답이다. 여기서는 답할 수 없다. */
  | { type: "asked"; id: string; item: ClaudeToolItem; questions: readonly AskedQuestion[]; /** 답을 읽지 못한 물음이 있을 때의 결과 글이다: 거절, 오류, 모르는 모양. */ unread: string }
  /** 모델이 그린 올바른 view 이다 (`ui_present`). 틀린 view 는 보통의 단계 줄로 남는다. */
  | { type: "view"; id: string; item: Extract<ThreadItem, { type: "mcpToolCall" }> }
  /** 이어서 만든 그림이다. 한 줄에 나란히 그린다. */
  | { type: "pictures"; id: string; items: GeneratedImageItem[]; gathered?: true }
  /** 따로 모양을 정하지 않은 아이템이다. `ItemView` 가 그린다. */
  | { type: "other"; id: string; item: ThreadItem };

// C2 records a request, not a native Codex execution. D2 changes only presentation,
// including already persisted C2 items. Never manufacture a command result or a patch.
export function isUnverifiedChatgptTool(item: ThreadItem): boolean {
  return item.type === "mcpToolCall"
    && (item as { akraExecution?: unknown }).akraExecution === "chatgptExecutionUnverified";
}

const ADVISORY_OUTCOME: Record<string, string> = {
  ok: t("conversation.outcomeOk"), process_failed: t("common.failed"), process_timeout: t("conversation.outcomeTimeout"), process_running: t("common.runningNow"),
  tool_error: t("conversation.outcomeToolError"), protocol_error: t("conversation.outcomeRefused"), exception: t("conversation.outcomeError"),
};

export type AdvisoryResult = { label: string; durationMs: number | null; exitCode: number | null };

/** plan 37 D1 decision A: the Tunnel's local record of this request. A reference, never verified. */
export function advisoryResult(item: ThreadItem): AdvisoryResult | null {
  if (!isUnverifiedChatgptTool(item)) return null;
  const value = (item as { akraObservation?: unknown }).akraObservation;
  if (!value || typeof value !== "object") return null;
  const { trust, outcome, durationMs, exitCode } = value as Record<string, unknown>;
  const label = typeof outcome === "string" && Object.hasOwn(ADVISORY_OUTCOME, outcome) ? ADVISORY_OUTCOME[outcome] : undefined;
  if (trust !== "localAdvisory" || label === undefined) return null;
  return {
    label,
    durationMs: typeof durationMs === "number" ? durationMs : null,
    exitCode: typeof exitCode === "number" ? exitCode : null,
  };
}

// Only the shim can classify the recorded request against the configured app ID.
// Legacy records without this hint and all unknown hints remain generic.
function chatgptRequestKind(item: Extract<StepItem, { type: "mcpToolCall" }>): StepKind {
  const kind = (item as { akraRequestKind?: unknown }).akraRequestKind;
  if (kind === "command") return "command";
  if (kind === "fileChange") return "edit";
  return "tool";
}

export function stepTestId(item: StepItem): string {
  if (item.type === "commandExecution") return "item-command";
  if (item.type === "fileChange") return "item-file-change";
  if (isUnverifiedChatgptTool(item)) {
    const kind = stepKind(item);
    if (kind === "command") return "item-command";
    if (kind === "edit") return "item-file-change";
  }
  return "item-tool";
}

function isStep(item: ThreadItem): item is StepItem {
  return (STEP_TYPES as readonly string[]).includes(item.type);
}

/** 말풍선에 보이는 사용자 글이다. 파일이나 보던 위치를 붙인 메시지는 JSON 하나로 가므로, 사람이 쓴 지시문만 보인다. */
export function userText(item: Extract<ThreadItem, { type: "userMessage" }>): string {
  return item.content.flatMap((input) => (input.type === "text" ? [parseFileMessage(input.text)?.instruction ?? shownUserText(input.text)] : [])).join("\n");
}

/** `parseFileMessage` 가 나눈 파일과 보던 위치이다. 사람이 줄에 단 의견은 `note` 이다. */
function fileMessageAttachments(text: string): UserAttachment[] {
  const message = parseFileMessage(text);
  if (!message) return [];
  const files = message.quotedContext.map(({ filePath, startLine, endLine, feedback }): UserAttachment => ({
    label: `${fileName(filePath)}:${lineSpan(startLine, endLine)}`,
    detail: filePath,
    ...(feedback.trim() && { note: feedback }),
  }));
  return message.viewing ? [...files, { label: t("conversation.viewedPlace", { place: viewingLabel(message.viewing) }) }] : files;
}

/** 복사할 글이다. 붙여넣은 글과, 사람이 줄에 단 의견도 넣는다. */
export function writtenText(block: Extract<TurnBlock, { type: "user" }>): string {
  const pasted = block.attachments.flatMap((shown) => "pasted" in shown ? [shown.pasted] : []);
  const notes = block.attachments.flatMap((shown) => "note" in shown && shown.note ? [`${shown.label} ${shown.note}`] : []);
  return [...pasted, block.text, ...notes].filter(Boolean).join("\n");
}

export function userAttachments(item: Extract<ThreadItem, { type: "userMessage" }>): UserAttachment[] {
  // Codex 앱은 이미지의 경로도 글에 적는다. 같은 파일이 이미지로도 왔으면 한 번만 보인다. 글에는 Windows 경로도 `/` 로 적는다.
  const plain = (path: string) => path.replaceAll("\\", "/");
  const pictures = item.content.flatMap((input) => input.type === "localImage" ? [plain(input.path)] : []);
  const files = (text: string) => requestFiles(text).filter(({ path }) => !pictures.includes(plain(path))).map(({ name, path }) => ({ label: name, detail: path }));
  return item.content.flatMap((input): UserAttachment[] => {
    switch (input.type) {
      case "text": return [...fileMessageAttachments(input.text), ...files(input.text), ...pastedTexts(input.text).map((pasted) => ({ pasted }))];
      // 창의 보안 정책이 data URL 만 허용한다. 다른 주소의 이미지는 읽지 않는다.
      case "image": return ["url" in input && input.url?.startsWith("data:image/") ? { image: input.url } : { label: t("conversation.image") }];
      case "localImage": return [{ label: t("conversation.imageNamed", { name: fileName(input.path) }), detail: input.path }];
      case "audio": return [{ label: t("conversation.audio") }];
      case "localAudio": return [{ label: t("conversation.audioNamed", { name: fileName(input.path) }), detail: input.path }];
      case "skill": return [{ label: t("conversation.skillNamed", { name: input.name }), detail: input.path }];
      case "mention": return [{ label: t("conversation.mentionNamed", { name: input.name }), detail: input.path }];
      default: return [{ label: t("conversation.attachment") }];
    }
  });
}

function fileName(path: string): string {
  return path.split(/[\\/]/).at(-1) || path;
}

/** 모델의 글을 화면에 보일 글로 바꾼다. Codex 앱이 브라우저 작업의 끝에 쓰는 표시(`::browser-complete{title="…"}`)와 예약된 턴의 태그만 바꾼다. `items` 는 그 턴의 아이템이다. 찾기도 이 글을 본다. */
export function shownAgentText(text: string, items: readonly ThreadItem[]): string {
  const done = /^\s*::browser-complete\{title="([^\n]*)"\}\s*$/.exec(text);
  return done ? [t("conversation.browserDone"), done[1]].filter(Boolean).join(" · ") : withoutHeartbeat(text, items);
}

/** Claude 의 `AskUserQuestion` 이다. 결과는 `"물음"="답", "물음"="답". …` 인 글 하나이다. 답에도 따옴표가 있을 수 있어서 아는 물음으로 나눈다. */
function askedQuestions(item: ThreadItem): { questions: AskedQuestion[]; unread: string } | null {
  if (item.type !== "dynamicToolCall" || item.namespace || item.tool !== "AskUserQuestion") return null;
  const asked = (item.arguments as { questions?: unknown } | null)?.questions;
  const questions = (Array.isArray(asked) ? asked : []).flatMap((each) => typeof each?.question === "string" ? [each.question as string] : []);
  const result = textParts(item.contentItems ?? []) ?? "";
  const starts = questions.map((question) => result.indexOf(`"${question}"="`));
  if (questions.length === 0) return null;
  return { unread: starts.some((start) => start < 0) ? result : "", questions: questions.map((question, index) => {
    const start = starts[index]!;
    const next = starts[index + 1] ?? -1;
    const end = next < 0 ? result.lastIndexOf('". ') : next - 3;
    return { question, answer: start < 0 ? null : result.slice(start + question.length + 4, end < start ? undefined : end) };
  }) };
}

/** 생각의 요약이다. Codex 는 거의 제목(`**…**`)만 쓴다. 쓰는 중인 제목은 별표가 덜 닫혀 있다. */
function thoughtText(summary: readonly string[]): string {
  return summary.join("\n").split("\n").map((line) => line.trim().replace(/^\*\*([^*]+)\*{0,2}$/, "$1").replace(/^\*+$/, "")).filter(Boolean).join("\n");
}

export function turnBlocks(items: readonly ThreadItem[]): TurnBlock[] {
  const blocks: TurnBlock[] = [];
  let thought = "";
  for (const item of items) {
    const last = blocks.at(-1);
    const asked = askedQuestions(item);
    const scheduled = heartbeatRequest(item);
    if (!isUnverifiedChatgptTool(item) && viewFromItem(item)) {
      blocks.push({ type: "view", id: item.id, item: item as Extract<ThreadItem, { type: "mcpToolCall" }> });
    } else if (!isUnverifiedChatgptTool(item) && isAskItem(item)) {
      blocks.push({ type: "ask", id: item.id, item });
    } else if (asked) {
      blocks.push({ type: "asked", id: item.id, item: item as ClaudeToolItem, ...asked });
    } else if (scheduled) {
      blocks.push({ type: "user", id: item.id, text: scheduled, attachments: [{ label: HEARTBEAT_LABEL }] });
    } else if (isStep(item)) {
      if (last?.type === "activity") {
        last.steps.push(item);
      } else {
        blocks.push({ type: "activity", id: item.id, steps: [item] });
      }
    } else if (item.type === "userMessage") {
      blocks.push({ type: "user", id: item.id, text: userText(item), attachments: userAttachments(item) });
    } else if (item.type === "agentMessage") {
      blocks.push({ type: "agent", id: item.id, text: shownAgentText(item.text, items), ...chatgptApprovalNotes(item), ...(item.phase === "commentary" && { commentary: true }) });
    } else if (item.type === "plan") {
      blocks.push({ type: "agent", id: item.id, text: item.text, plan: true });
    } else if (item.type === "reasoning") {
      // 요약이 없는 생각은 보여 줄 것이 없다. 앞과 같은 생각은 다시 보이지 않는다: 쓰는 중이면 앞의 글과 달라질 때까지 기다린다.
      const text = thoughtText(item.summary);
      if (text && !thought.startsWith(text)) blocks.push({ type: "reasoning", id: item.id, text: thought = text });
    } else if (item.type === "imageGeneration") {
      if (last?.type === "pictures") last.items.push(item);
      else blocks.push({ type: "pictures", id: item.id, items: [item] });
    } else {
      blocks.push({ type: "other", id: item.id, item });
    }
  }
  return blocks;
}

type Written = Extract<ThreadItem, { type: "agentMessage" | "plan" }>;
/** 모델이 쓴 글이다. 글이 오지 않은 계획은 뺀다. */
const isWritten = (item: ThreadItem): item is Written => item.type === "agentMessage" || (item.type === "plan" && item.text.trim() !== "");

/** 복사할 답이다. 일하는 동안 쓴 글은 모델이 그렇게 표시했을 때 뺀다. 그런 글뿐이면 모두 준다. */
export function answerText(items: readonly ThreadItem[]): string {
  const written = items.filter(isWritten);
  const answers = written.filter((item) => item.type === "plan" || item.phase !== "commentary");
  return (answers.length > 0 ? answers : written).map((item) => shownAgentText(item.text, items)).join("\n\n");
}

/** 답에 이르는 과정이다: 이어진 도구 호출과 생각, 그 사이에 쓴 글이다. */
export type WorkBlock = { type: "work"; id: string; blocks: TurnBlock[] };

function isWork(block: TurnBlock): boolean {
  return block.type === "activity" || block.type === "reasoning" || (block.type === "agent" && block.commentary === true)
    || (block.type === "other" && block.item.type === "contextCompaction");
}

/**
 * 이어진 과정을 묶는다. 사람의 글, 답, 물음과 그림은 묶지 않는다. 진행 중에도 같게 묶는다: 끝날 때 묶으면 펼친 출력이 다시 만들어지며 접힌다.
 * `gather` 이면 과정 사이에 흩어진 그림을 과정 뒤에 모은다. 한 장씩 만드는 턴에서 접은 과정과 그림이 번갈아 되풀이되지 않는다.
 */
export function groupWork(blocks: readonly TurnBlock[], gather = false): (TurnBlock | WorkBlock)[] {
  const shown: (TurnBlock | WorkBlock)[] = [];
  for (const block of blocks) {
    const last = shown.at(-1);
    const pictures = gather && last?.type === "pictures" ? last : undefined;
    const work = pictures ? shown.at(-2) : last;
    if (gather && block.type === "pictures") {
      if (pictures) pictures.items.push(...block.items);
      else shown.push({ ...block, items: [...block.items], gathered: true });
    } else if (!isWork(block)) shown.push(block);
    else if (work?.type === "work") work.blocks.push(block);
    else shown.splice(shown.length - (pictures ? 1 : 0), 0, { type: "work", id: `work:${block.id}`, blocks: [block] });
  }
  return shown;
}

/** 답이 나온 턴만 과정을 접는다. 모델이 답을 표시하지 않았으면 가려낼 수 없으므로 접지 않는다. */
export function foldsWork(turn: { status: TurnStatus; items: readonly ThreadItem[] }): boolean {
  return turn.status === "completed" && turn.items.some((item) => isWritten(item) && (item.type === "plan" || item.phase === "final_answer"));
}

// The shim adds its tool approval notes to the answer, e.g. an Allow once whose result is unknown.
function chatgptApprovalNotes(item: ThreadItem): { approvals?: string[] } {
  const notes = (item as { akraToolApprovals?: unknown }).akraToolApprovals;
  const approvals = Array.isArray(notes) ? notes.filter((note): note is string => typeof note === "string") : [];
  return approvals.length > 0 ? { approvals } : {};
}

/** Claude Code 의 도구 중 읽기, 검색, 하위 작업이다. 나머지는 도구로 센다. */
const CLAUDE_TOOL_KIND = new Map<string, StepKind>([["Read", "read"], ["Grep", "search"], ["Glob", "search"], ["WebSearch", "web"], ["WebFetch", "web"], ["Agent", "agent"]]);

/** 명령이 파일 읽기나 검색 하나이면 그 종류로, 아니면 명령으로 본다. */
export function stepKind(item: StepItem): StepKind {
  if (item.type === "mcpToolCall" && isUnverifiedChatgptTool(item)) return chatgptRequestKind(item);
  if (item.type === "fileChange") return "edit";
  if (item.type === "webSearch") return "web";
  if (item.type === "imageView") return "image";
  if (item.type === "sleep" || (item.type === "collabAgentToolCall" && item.tool === "wait")) return "wait";
  if (item.type === "subAgentActivity" || item.type === "collabAgentToolCall") return "agent";
  if (item.type === "dynamicToolCall" && !item.namespace) return CLAUDE_TOOL_KIND.get(item.tool) ?? "tool";
  if (item.type !== "commandExecution") return "tool";
  const [action, ...rest] = item.commandActions ?? [];
  if (action && rest.length === 0 && (action.type === "read" || action.type === "search")) return action.type;
  return "command";
}

export interface WebResult { title: string; url: string; host: string; snippet: string }

/** 웹 검색이 찾거나 연 페이지이다. 기록의 모양은 정해져 있지 않으므로 웹 주소가 있는 것만 쓴다. */
export function webResults(item: StepItem): WebResult[] {
  if (item.type !== "webSearch") return [];
  const found = new Map<string, WebResult>();
  for (const result of item.results ?? []) {
    const { title, url, snippet } = (result ?? {}) as { title?: unknown; url?: unknown; snippet?: unknown };
    if (typeof url !== "string" || !/^https?:\/\//i.test(url) || !URL.canParse(url) || found.has(url)) continue;
    const host = new URL(url).hostname.replace(/^www\./, "");
    // 연 페이지의 짧은 글은 줄 수 같은 도구의 말이다.
    found.set(url, { url, host, title: typeof title === "string" && title.trim() ? title.trim() : url, snippet: item.action?.type === "search" && typeof snippet === "string" ? snippet.trim() : "" });
  }
  return [...found.values()];
}

/** 검색어, 연 페이지의 제목, 페이지 안에서 찾은 글을 쓴다. 제목이 없으면 주소이다. 동작을 모르면 아이템의 검색어나 찾은 페이지를 쓴다. */
function webSearchLabel(item: Extract<StepItem, { type: "webSearch" }>): string {
  const action = item.action;
  if (action?.type === "search") return action.queries?.join(", ") || action.query || item.query;
  const [first, ...rest] = webResults(item);
  const page = first && `${first.title === first.url ? first.url : `${first.title} · ${first.host}`}${rest.length > 0 ? ` ${t("conversation.moreResults", { count: rest.length })}` : ""}`;
  if (action?.type === "openPage") return page || action.url || item.query;
  if (action?.type === "findInPage") return [action.pattern, page || action.url].filter(Boolean).join(" · ") || item.query;
  return item.query || page || "";
}

const AGENT_ACTIVITY: Record<Extract<StepItem, { type: "subAgentActivity" }>["kind"], string> = { started: t("conversation.agentStarted"), interacted: t("conversation.agentInstructed"), interrupted: t("conversation.agentStopped"), completed: t("conversation.agentEnded") };
type AgentCall = Extract<StepItem, { type: "collabAgentToolCall" }>;
const AGENT_CALL: Record<AgentCall["tool"], string> = { spawnAgent: t("conversation.agentStarted"), sendInput: t("conversation.agentInstructed"), sendMessage: t("conversation.agentInstructed"), followupTask: t("conversation.agentInstructed"), resumeAgent: t("conversation.agentResumed"),
  wait: t("conversation.agentAnswer"), closeAgent: t("conversation.agentClosed"), interruptAgent: t("conversation.agentStopped"), listAgents: t("conversation.agentListed") };

/** 모델이 코드를 실행하는 도구(`cua_repl.js`, `node_repl.js`)이다. 모델은 호출마다 사람이 읽을 제목을 쓴다. */
export function codeCall(item: StepItem): { code: string; title: string | null } | null {
  if (item.type !== "mcpToolCall" || item.tool !== "js" || isUnverifiedChatgptTool(item)) return null;
  const { code, title } = (item.arguments ?? {}) as { code?: unknown; title?: unknown };
  return typeof code === "string" ? { code, title: typeof title === "string" && title.trim() ? title.trim() : null } : null;
}

/** Codex 는 큰 결과의 가운데를 이 표시로 바꾸어 남긴다. 그 옆의 이스케이프도 끊어질 수 있다. */
const CUT = /…\d+ (?:chars|tokens) truncated…/;
const CUT_NOTE = { type: "text", text: t("conversation.resultCut") };

/** 가운데가 잘려서 읽을 수 없는 JSON 에서 남은 글을 찾는다. 글 안에서 잘렸으면 표시 뒤는 대개 그림의 조각이므로 버린다. */
function cutParts(json: string): { type: string; text: string }[] {
  const parts = [...json.matchAll(/"type":"text","text":"([^"\\]*(?:\\.[^"\\]*)*)"/g)].map(([, body = ""]) => {
    const readable = /^[^\\]*(?:\\(?:u[0-9a-fA-F]{4}|["\\/bfnrt])[^\\]*)*/.exec(body.split(CUT)[0]!)![0];
    return { type: "text", text: JSON.parse(`"${readable}"`) as string };
  });
  return [...parts, CUT_NOTE];
}

/** 화면이 보일 줄 아는 내용이다. 다른 것(`resource_link` 등)이 있으면 풀지 않는다: 원본에서만 볼 수 있다. */
const isShown = (part: unknown) => ["text", "image"].includes(String((part as { type?: unknown } | null)?.type));

type McpResult = NonNullable<Extract<StepItem, { type: "mcpToolCall" }>["result"]>;
type McpContent = { parts: readonly unknown[]; meta: unknown };
const mcpContents = new WeakMap<McpResult, McpContent>();

/** Codex 는 어떤 결과를 통째로 JSON 으로 바꾸어 글 하나에 넣는다: `{"content":[…],"_meta":{…}}`. 안쪽의 내용을 쓴다. */
function mcpContent(result: McpResult | null | undefined): McpContent {
  if (!result) return { parts: [], meta: null };
  const known = mcpContents.get(result);
  if (known) return known;
  let meta: unknown = result._meta;
  const parts = result.content.flatMap((part): readonly unknown[] => {
    const text = (part as { text?: unknown } | null)?.text;
    if (typeof text !== "string" || !text.startsWith('{"content":[')) return [part];
    try {
      const inner = JSON.parse(text) as { content: unknown[]; _meta?: unknown };
      if (inner.content.length === 0 || !inner.content.every(isShown)) return [part];
      meta ??= inner._meta;
      return inner.content;
    } catch {
      return CUT.test(text) ? cutParts(text) : [part];
    }
  });
  const content = { parts, meta };
  mcpContents.set(result, content);
  return content;
}

/** 도구가 돌려준 그림의 data URL 이다. 가운데가 잘린 그림은 그릴 수 없다. */
export function stepPictures(item: StepItem): string[] {
  if (item.type !== "mcpToolCall" || isUnverifiedChatgptTool(item)) return [];
  return mcpContent(item.result).parts.flatMap((part) => {
    const { type, data, mimeType } = (part ?? {}) as { type?: unknown; data?: unknown; mimeType?: unknown };
    return type === "image" && typeof data === "string" && !CUT.test(data) && /^image\/(?:png|jpeg|webp|gif)$/.test(String(mimeType)) ? [`data:${String(mimeType)};base64,${data}`] : [];
  });
}

/** 브라우저 도구가 끝난 때의 페이지이다. Codex 가 결과의 `_meta` 에 남긴다. 묶인 결과에서는 그림의 가운데가 잘려 있을 때가 많다. */
export function stepPage(item: StepItem): { url: string; picture: string } | null {
  if (item.type !== "mcpToolCall" || isUnverifiedChatgptTool(item)) return null;
  const surface = (mcpContent(item.result).meta as { "codex/toolSurface"?: { screenshot?: { pageUrl?: unknown; url?: unknown } } } | null)?.["codex/toolSurface"];
  const { pageUrl, url } = surface?.screenshot ?? {};
  return typeof url === "string" && !CUT.test(url) && /^data:image\/(?:png|jpeg|webp);base64,/.test(url) ? { url: typeof pageUrl === "string" ? pageUrl : "", picture: url } : null;
}

/** 작업하며 본 그림이다. `url` 은 기록에 든 그림이고 `path` 는 이 PC 의 파일이다. */
export type SeenPicture = { id: string; name: string } & ({ url: string } | { path: string });

/** 단계의 그림을 본 차례로 준다. 같은 파일을 여러 번 보았어도 지금의 내용만 있으므로 한 번만 준다. */
export function seenPictures(steps: readonly StepItem[]): SeenPicture[] {
  const files = new Set<string>();
  return steps.flatMap((step): SeenPicture[] => {
    if (step.type === "imageView") {
      if (files.has(step.path)) return [];
      files.add(step.path);
      return [{ id: step.id, name: step.path.split(/[\\/]/).at(-1) ?? step.path, path: step.path }];
    }
    const urls = stepPictures(step);
    const page = urls.length === 0 ? stepPage(step) : null;
    return page ? [{ id: step.id, name: page.url || stepSummary(step), url: page.picture }] : urls.map((url, index) => ({ id: `${step.id}:${index}`, name: stepSummary(step), url }));
  });
}

function toolLabel(item: Extract<StepItem, { type: "mcpToolCall" }>): string {
  // 실행하지 않은 요청이다. 인자는 사람이 펼쳐서 볼 때만 보인다.
  if (isUnverifiedChatgptTool(item)) return `${item.server}.${item.tool}`;
  const title = codeCall(item)?.title;
  if (title) return title;
  // `codex_apps` 는 연결한 앱을 모두 담는 서버이다. 앱의 이름은 도구의 이름에 있다.
  const name = item.appContext?.appName ? `${item.appContext.appName} · ${item.appContext.actionName ?? item.tool}` : item.server === "codex_apps" ? item.tool : `${item.server}.${item.tool}`;
  return [name, callTarget(item.arguments)].filter(Boolean).join(" · ");
}

/** 이름은 경로의 끝에 있다. 긴 절대 경로는 이름이 잘린다. 같은 이름이 많아서 폴더 하나를 붙인다. */
const shortPath = (path: string) => path.split(/[\\/]/).slice(-2).join("/");

// `description` 은 없다. 앱의 도구에서는 본문일 때가 많다.
const SUBJECT_NAMES = ["title", "subject", "summary", "pattern", "query", "url", "skill", "name", "status"];
// Claude 의 도구에서 `description` 은 짧은 한 줄이다. 도우미의 `name` 보다 많은 것을 말한다.
const CLAUDE_SUBJECT_NAMES = ["subject", "description", ...SUBJECT_NAMES];
const COMMAND_NAMES = ["cmd", "command"];
const PATH_NAMES = ["file_path", "path", "sourcePath"];
const NUMBER_NAMES = ["pr_number", "pull_number", "issue_number", "number"];

/** 도구는 이름만으로 무엇을 했는지 알 수 없다. 인자에서 대상을 찾는다. 도구마다 다르게 부르므로 흔한 이름만 안다. */
function callTarget(args: unknown, subjects = SUBJECT_NAMES): string {
  const input = (args ?? {}) as Record<string, unknown>;
  const first = (names: string[], fits = (_: string) => true) => names.map((name) => input[name]).find((value): value is string => typeof value === "string" && value.trim() !== "" && fits(value.trim()));
  // 여러 줄은 제목이 아니라 본문이다.
  const [subject, command, path] = [first(subjects, (value) => !value.includes("\n")), first(COMMAND_NAMES), first(PATH_NAMES)];
  const number = NUMBER_NAMES.map((name) => input[name]).find((value) => typeof value === "number");
  return [number !== undefined && `#${String(number)}`, subject?.trim(), command && commandTitle(command, ""), path && shortPath(path)].filter(Boolean).join(" · ");
}

/** Claude Code 의 `TaskStop` 과 `SendMessage` 는 결과를 JSON 으로 준다. 다른 도구의 JSON 은 그대로 둔다. */
function claudeResult(item: ClaudeToolItem): { message?: unknown; command?: unknown } | null {
  if (item.namespace || (item.tool !== "TaskStop" && item.tool !== "SendMessage")) return null;
  try { return JSON.parse(textParts(item.contentItems ?? []) ?? "") as object | null; } catch { return null; }
}

function dynamicToolLabel(item: ClaudeToolItem): string {
  // 인자에는 id 만 있다. 무엇을 멈췄는지는 결과에 있다.
  const stopped = item.tool === "TaskStop" ? claudeResult(item)?.command : null;
  if (typeof stopped === "string") return `TaskStop · ${commandTitle(stopped, "")}`;
  const target = callTarget(item.arguments, item.namespace ? SUBJECT_NAMES : CLAUDE_SUBJECT_NAMES);
  if (item.namespace) return [`${item.namespace}.${item.tool}`, target].filter(Boolean).join(" · ");
  return stepKind(item) === "tool" || !target ? [item.tool, target].filter(Boolean).join(" · ") : target;
}

export function stepLabel(item: StepItem): string {
  if (item.type === "sleep") return formatDuration(item.durationMs);
  if (item.type === "subAgentActivity") return `${fileName(item.agentPath)} · ${AGENT_ACTIVITY[item.kind] ?? item.kind}`;
  if (item.type === "functionCallOutput") return [item.namespace, item.name].filter(Boolean).join(".");
  if (item.type === "webSearch") return webSearchLabel(item);
  if (item.type === "imageView") return fileName(item.path);
  if (item.type === "fileChange") return item.changes.map((change) => shortPath(change.path)).join(", ");
  if (item.type === "mcpToolCall") return toolLabel(item);
  if (item.type === "dynamicToolCall") return dynamicToolLabel(item);
  if (item.type === "collabAgentToolCall") return AGENT_CALL[item.tool] ?? item.tool;
  // Claude 가 명령에 붙인 설명이다. 명령은 펼치면 보인다.
  const { akraTitle } = item as { akraTitle?: unknown };
  if (typeof akraTitle === "string" && akraTitle.trim()) return akraTitle;
  const action = item.commandActions?.[0];
  const kind = stepKind(item);
  if (kind === "read" && action?.type === "read") return action.name;
  if (kind === "search" && action?.type === "search") return [action.query, action.path].filter(Boolean).join(" · ") || item.command;
  return commandTitle(commandScript(item.command, item.commandActions), item.cwd ?? "");
}

const SUMMARY_LIMIT = 120;
// shortcut: 흔한 모양(`KEY=값`, `--token 값`, `Bearer 값`)만 가린다. 다른 모양의 비밀이 보이면 규칙을 더한다.
const SECRET_VALUE = /((?:token|secret|passw(?:or)?d|api[-_]?key|authorization|credential)[\w-]*(?:\s*[=:]\s*|\s+)|bearer\s+)("[^"]*"|'[^']*'|(?:bearer\s+)?\S+)/gi;

/** 접힌 카드에 쓰는 대상 요약이다 (#2378). 첫 줄만 쓰고, 비밀 값은 가리고, 길면 자른다. 전체 글은 펼친 카드에 있다. */
export function stepSummary(item: StepItem): string {
  const line = (stepLabel(item).trim().split("\n")[0] ?? "").replace(SECRET_VALUE, "$1***");
  return line.length > SUMMARY_LIMIT ? `${line.slice(0, SUMMARY_LIMIT)}…` : line;
}

/** 종료 코드가 1 이지만 실패가 아닌 찾기이다. */
function endedWithoutMatch(item: StepItem): boolean {
  return item.type === "commandExecution" && item.status === "failed" && item.exitCode === 1
    && foundNothing(item.command, commandScript(item.command, item.commandActions), item.aggregatedOutput ?? "");
}

/** 아이템의 상태와 턴의 상태로 정한다. 턴이 끝났는데 아직 실행 중이라는 아이템은 끝을 확인할 수 없다. */
export function stepStatus(item: StepItem, turnStatus: TurnStatus): StepStatus {
  // A completed, failed or interrupted turn is not proof of this request's execution.
  if (isUnverifiedChatgptTool(item)) return "unknown";
  // 웹 검색, 본 그림, 기다림 같은 아이템에는 상태가 없다. 끝난 뒤에만 온다.
  if (!("status" in item)) return "ok";
  if (item.status === "completed") return item.type === "dynamicToolCall" && item.success === false ? "failed" : "ok";
  if (item.status === "interrupted") return "interrupted";
  if (item.status !== "inProgress") return endedWithoutMatch(item) ? "ok" : "failed";
  if (turnStatus === "inProgress") return "running";
  return turnStatus === "interrupted" ? "interrupted" : "unknown";
}

function textParts(parts: readonly unknown[]): string | null {
  const text = parts.flatMap((part) => (typeof (part as { text?: unknown } | null)?.text === "string" ? [(part as { text: string }).text] : []));
  return text.length > 0 ? text.join("\n") : null;
}

/** 펼친 카드에 쓰는 보존된 출력과 오류이다 (#2378). 없으면 null 이다. */
export function stepDetail(item: StepItem): { command?: string; fullCommand?: string; request?: string; note?: string; output: string | null; error: string | null } {
  // 페이지는 결과 목록에 있다. 검색어는 줄에서 잘릴 수 있다.
  if (item.type === "webSearch") return { output: item.action?.type === "openPage" && webResults(item).length > 0 ? null : webSearchLabel(item) || null, error: null };
  if (item.type === "imageView") return { output: item.path, error: null };
  if (item.type === "functionCallOutput") return { output: typeof item.output === "string" ? item.output : textParts(item.output), error: null };
  if (item.type === "commandExecution") {
    const command = commandScript(item.command, item.commandActions);
    return { command, ...(command !== item.command && { fullCommand: item.command }), output: item.aggregatedOutput?.trimEnd() || null,
      ...(endedWithoutMatch(item) ? { note: t("conversation.exitOne"), error: null } : { error: item.exitCode ? t("conversation.exitCode", { code: item.exitCode }) : null }) };
  }
  if (item.type === "mcpToolCall") {
    // Keep recorded arguments out of the output. The request card reveals them separately.
    const { akraNotice, akraNoticeText } = item as { akraNotice?: unknown; akraNoticeText?: unknown };
    const parts = Array.isArray(akraNoticeText) ? akraNoticeText.map((own) => hostText("", own)) : [];
    const notice = parts.length > 0 && parts.every(Boolean) ? parts.join(" ") : akraNotice;
    if (isUnverifiedChatgptTool(item)) {
      const base = typeof notice === "string" && notice.trim()
        ? notice : t("conversation.chatgptToolRequest");
      const advisory = advisoryResult(item);
      const record = advisory && [t("conversation.tunnelRecord", { label: advisory.label }),
        advisory.exitCode !== null ? t("conversation.exitCode", { code: advisory.exitCode }) : null,
        advisory.durationMs !== null ? formatDuration(advisory.durationMs) : null].filter(Boolean).join(" · ");
      return { output: record ? `${base}\n${record}` : base, error: null };
    }
    const output = textParts(mcpContent(item.result).parts) ?? (typeof notice === "string" ? notice : null);
    return { output, error: item.error?.message ?? null };
  }
  if (item.type === "dynamicToolCall") {
    // 하위 작업에 준 지시, 보낸 메시지, 지켜보는 명령, 스킬에 준 말이다. 결과만으로는 무엇을 시켰는지 알 수 없다.
    const input = (item.arguments ?? {}) as Record<string, unknown>;
    const request = item.namespace ? undefined : ["prompt", "message", "command", "args"].map((name) => input[name]).find((value) => typeof value === "string" && value.trim() !== "");
    const { message, command } = claudeResult(item) ?? {};
    // 멈춘 명령은 따로 보인다. `message` 는 끝에 같은 명령을 한 번 더 쓰고, 길면 자른다.
    if (typeof message === "string" && typeof command === "string") return { request: command, output: message.split(` (${command.slice(0, 40)}`)[0]!, error: null };
    return { ...(typeof request === "string" && { request }), output: typeof message === "string" ? message : textParts(item.contentItems ?? []), error: null };
  }
  return { output: null, error: null };
}

export function activitySummary(steps: readonly StepItem[]): string {
  const count = (kind: StepKind) => steps.filter((step) => !isUnverifiedChatgptTool(step) && stepKind(step) === kind).length;
  const requests = (kind: StepKind) => steps.filter((step) => isUnverifiedChatgptTool(step) && stepKind(step) === kind).length;
  const parts = [
    count("read") > 0 ? t("conversation.didRead", { count: count("read") }) : null,
    count("search") > 0 ? t("conversation.didSearch", { count: count("search") }) : null,
    count("edit") > 0 ? t("conversation.didEdit", { count: count("edit") }) : null,
    count("command") > 0 ? t("conversation.didRun", { count: count("command") }) : null,
    count("tool") > 0 ? t("conversation.didTool", { count: count("tool") }) : null,
    count("web") > 0 ? t("conversation.didWeb", { count: count("web") }) : null,
    count("image") > 0 ? t("conversation.didSee", { count: count("image") }) : null,
    count("agent") > 0 ? t("conversation.didAgent", { count: count("agent") }) : null,
    count("wait") > 0 ? t("conversation.didWait", { count: count("wait") }) : null,
    requests("command") > 0 ? t("conversation.askedRun", { count: requests("command") }) : null,
    requests("edit") > 0 ? t("conversation.askedEdit", { count: requests("edit") }) : null,
    requests("tool") > 0 ? t("conversation.askedTool", { count: requests("tool") }) : null,
    steps.some(isUnverifiedChatgptTool) ? t("conversation.runUnconfirmed") : null,
  ];
  return parts.filter(Boolean).join(" · ");
}

/** 걸린 시간을 짧게 쓴다: `0.4초`, `12초`, `2분 14초`. */
export function formatDuration(ms: number): string {
  if (ms < 10_000) return t("conversation.seconds", { seconds: (ms / 1000).toFixed(1) });
  const seconds = Math.round(ms / 1000);
  const minutes = Math.floor(seconds / 60);
  const hours = Math.floor(minutes / 60);
  if (hours >= 24) return t("conversation.daysHours", { days: Math.floor(hours / 24), hours: hours % 24 });
  if (hours > 0) return t("conversation.hoursMinutes", { hours, minutes: minutes % 60 });
  return minutes > 0 ? t("conversation.minutesSeconds", { minutes, seconds: seconds % 60 }) : t("conversation.seconds", { seconds });
}
