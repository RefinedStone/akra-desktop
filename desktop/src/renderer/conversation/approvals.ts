// 서버 요청을 화면용 값으로 바꾼다 (P3 §6.4, #2836). 명령 실행·파일 변경 승인, 추가 권한 승인, 도구의 사용자 입력,
// MCP elicitation 을 다룬다. 명령·파일 승인은 응답 타입이 정한 값 중 세 가지만 보여 준다.
import { hostText } from "../session/hostText";
import type { McpServerElicitationRequestResponse } from "../../shared/protocol/generated/v2/McpServerElicitationRequestResponse";
import type { NetworkApprovalContext } from "../../shared/protocol/generated/v2/NetworkApprovalContext";
import type { PermissionsRequestApprovalResponse } from "../../shared/protocol/generated/v2/PermissionsRequestApprovalResponse";
import type { RequestPermissionProfile } from "../../shared/protocol/generated/v2/RequestPermissionProfile";
import type { ToolRequestUserInputQuestion } from "../../shared/protocol/generated/v2/ToolRequestUserInputQuestion";
import type { ToolRequestUserInputResponse } from "../../shared/protocol/generated/v2/ToolRequestUserInputResponse";
import type { CommandAction } from "../../shared/protocol/generated/v2/CommandAction";
import type { JsonRpcId } from "../rpc/jsonRpcClient";
import { commandScript } from "./commandText";
import { type ElicitationField, elicitationFields } from "../../shared/elicitation";

export { elicitationFields } from "../../shared/elicitation";
export type { ElicitationField } from "../../shared/elicitation";

/** writeStdin 은 이미 실행 중인 프로세스(터미널)에 입력을 보내는 승인이다. 새 명령 실행과 구분해 보여 준다. */
export type ApprovalKind = "command" | "writeStdin" | "fileChange" | "permissions" | "mcpTool" | "userInput" | "elicitation";
export type ApprovalDecision = "accept" | "acceptForSession" | "decline";

/** 허용·거부 버튼으로 답하는 요청이다. 나머지(사용자 입력, elicitation)는 자기 양식으로 답한다. */
export function answersWithDecision(kind: ApprovalKind): boolean {
  return kind === "command" || kind === "writeStdin" || kind === "fileChange" || kind === "permissions" || kind === "mcpTool";
}

/**
 * 사람이 허락하는 요청이다. 나머지는 사람이 답을 쓰는 질문이다. 칸도 주소도 없는 MCP 요청은 도구를 써도 되는지 묻는 것이다
 * (ChatGPT 의 도구 승인, Codex 의 MCP 도구 승인).
 */
export function asksPermission({ kind, elicitation }: Pick<PendingApproval, "kind" | "elicitation">): boolean {
  return answersWithDecision(kind) || (elicitation?.url === null && elicitation.fields?.length === 0);
}

export interface ElicitationRequest {
  serverName: string;
  message: string;
  /** url 방식이면 사용자가 열어 볼 주소이다. */
  url: string | null;
  /** 양식 방식이면 칸 목록이다. 그릴 수 없는 스키마이면 null 이고, 수락 없이 거절·취소만 할 수 있다. */
  fields: ElicitationField[] | null;
}

/** Codex 가 MCP 도구를 부르기 전에 묻는 것이다. */
export interface McpToolCall {
  /** 서버와 도구의 이름이다. */
  name: string;
  /** 도구에 보낼 값이다. */
  params: { name: string; value: string }[];
  /** 이 세션 동안 다시 묻지 않게 할 수 있다. */
  session: boolean;
}

export const APPROVAL_DECISIONS: readonly ApprovalDecision[] = ["accept", "acceptForSession", "decline"];

export interface PendingApproval {
  requestId: JsonRpcId;
  kind: ApprovalKind;
  threadId: string;
  turnId: string;
  itemId: string;
  /** 셸을 뺀 명령이다. */
  command: string | null;
  /** 셸까지 있는 명령이다. `command` 와 다를 때만 있다. */
  fullCommand?: string;
  cwd: string | null;
  reason: string | null;
  /** 허용하면 접속할 곳이다. */
  network?: NetworkApprovalContext;
  /** 허용하면 이 세션 동안 쓸 수 있는 폴더이다. */
  grantRoot?: string;
  permissions?: RequestPermissionProfile;
  questions?: ToolRequestUserInputQuestion[];
  elicitation?: ElicitationRequest;
  tool?: McpToolCall;
}

const APPROVAL_METHODS: Record<string, ApprovalKind> = {
  "item/commandExecution/requestApproval": "command",
  "item/fileChange/requestApproval": "fileChange",
  "item/permissions/requestApproval": "permissions",
  "item/tool/requestUserInput": "userInput",
  "mcpServer/elicitation/request": "elicitation",
};

function optionalString(value: unknown): string | null {
  return typeof value === "string" && value.length > 0 ? value : null;
}

function record(value: unknown): Record<string, unknown> | null {
  return value !== null && typeof value === "object" && !Array.isArray(value) ? value as Record<string, unknown> : null;
}

/** ChatGPT 의 승인 카드이다. `details` 는 ChatGPT 페이지의 글이므로 옮기지 않는다. */
function cardText(sent: string, own: unknown): string {
  const card = record(own);
  if (!card || !["string", "undefined"].includes(typeof (card.details ?? undefined))) return sent;
  const lead = hostText("", card.lead), note = hostText("", card.note);
  return lead && note ? [lead, optionalString(card.details), note].filter(Boolean).join("\n\n") : sent;
}

function toElicitation(fields: Record<string, unknown>): ElicitationRequest | null {
  if (typeof fields.serverName !== "string" || typeof fields.message !== "string") return null;
  const url = fields.mode === "url" && typeof fields.url === "string" ? fields.url : null;
  return {
    serverName: fields.serverName,
    message: cardText(fields.message, fields.akraMessage),
    url,
    fields: url === null ? elicitationFields(fields.requestedSchema) : null,
  };
}

function paramText(value: unknown): string {
  if (typeof value === "string") return value;
  const line = JSON.stringify(value);
  return line.length <= 80 ? line : JSON.stringify(value, null, 2);
}

/**
 * MCP 도구의 승인은 칸이 없는 양식이고 내용은 `_meta` 에 있다. 형식은 openai/codex 의 `core/src/mcp_tool_call.rs` 와
 * `protocol/src/mcp_approval_meta.rs` 에서 확인했다 (2026-12-27).
 */
function toMcpToolCall(value: unknown, { serverName, message, fields }: ElicitationRequest): McpToolCall | null {
  const meta = record(value);
  if (meta?.codex_approval_kind !== "mcp_tool_call" || fields?.length !== 0) return null;
  const listed = Array.isArray(meta.tool_params_display) ? meta.tool_params_display : [];
  const shown = listed.flatMap((item) => {
    const param = record(item);
    const name = optionalString(param?.display_name) ?? optionalString(param?.name);
    return param && name && param.value !== undefined ? [[name, param.value] as const] : [];
  });
  // 읽지 못한 값이 하나라도 있으면 도구에 보낼 값을 그대로 보인다. 일부만 보이고 묻지 않는다.
  const raw = record(meta.tool_params);
  const params = raw && shown.length < Math.max(listed.length, 1) ? Object.entries(raw) : shown;
  // 옛 Codex 는 도구의 이름을 글에만 넣는다.
  const tool = optionalString(meta.tool_title) ?? optionalString(meta.tool_name) ?? /run tool "([^"]+)"/.exec(message)?.[1];
  return {
    name: [optionalString(meta.connector_name) ?? serverName, tool].filter(Boolean).join(" · "),
    params: params.map(([name, param]) => ({ name, value: paramText(param) })),
    session: [meta.persist].flat().includes("session"),
  };
}

/** 다루는 서버 요청이면 화면용 값을, 아니면 null 을 돌려준다. */
export function toPendingApproval(method: string, params: unknown, requestId: JsonRpcId): PendingApproval | null {
  const kind = APPROVAL_METHODS[method];
  const fields = record(params);
  if (!kind || !fields || typeof fields.threadId !== "string") {
    return null;
  }
  const approval: PendingApproval = {
    requestId,
    kind: kind === "command" && fields.kind === "writeStdin" ? "writeStdin" : kind,
    threadId: fields.threadId,
    turnId: String(fields.turnId ?? ""),
    itemId: String(fields.itemId ?? ""),
    command: optionalString(fields.command),
    cwd: optionalString(fields.cwd),
    reason: hostText(optionalString(fields.reason) ?? "", fields.hostText) || null,
  };
  if (approval.command && Array.isArray(fields.commandActions)) {
    const full = approval.command;
    approval.command = commandScript(full, fields.commandActions as CommandAction[]);
    if (approval.command !== full) approval.fullCommand = full;
  }
  const network = record(fields.networkApprovalContext);
  if (typeof network?.host === "string") approval.network = network as NetworkApprovalContext;
  const grantRoot = optionalString(fields.grantRoot);
  if (grantRoot) approval.grantRoot = grantRoot;
  if (kind === "permissions") {
    const permissions = record(fields.permissions);
    return permissions ? { ...approval, permissions: permissions as RequestPermissionProfile } : null;
  }
  if (kind === "userInput") {
    const questions = Array.isArray(fields.questions) ? fields.questions : null;
    return questions && questions.every((question) => typeof record(question)?.id === "string")
      ? { ...approval, questions: questions as ToolRequestUserInputQuestion[] }
      : null;
  }
  if (kind === "elicitation") {
    const elicitation = toElicitation(fields);
    if (!elicitation) return null;
    const tool = toMcpToolCall(fields._meta, elicitation);
    return tool ? { ...approval, kind: "mcpTool", reason: elicitation.message, tool } : { ...approval, elicitation };
  }
  return approval;
}

/** 추가 권한 승인의 응답이다. 허용은 요청한 권한을, 거부는 빈 권한을 준다. */
export function permissionsResponse(requested: RequestPermissionProfile, decision: ApprovalDecision): PermissionsRequestApprovalResponse {
  if (decision === "decline") return { permissions: {}, scope: "turn" };
  return {
    permissions: {
      ...(requested.network ? { network: requested.network } : {}),
      ...(requested.fileSystem ? { fileSystem: requested.fileSystem } : {}),
    },
    scope: decision === "acceptForSession" ? "session" : "turn",
  };
}

/** MCP 도구 승인의 응답이다. */
export function mcpToolResponse(decision: ApprovalDecision): McpServerElicitationRequestResponse {
  return { action: decision === "decline" ? "decline" : "accept", content: null, _meta: decision === "acceptForSession" ? { persist: "session" } : null };
}

/** 사용자 입력의 응답이다. 답하지 않은 질문은 넣지 않는다. */
export function userInputResponse(answers: Record<string, string>): ToolRequestUserInputResponse {
  return {
    answers: Object.fromEntries(
      Object.entries(answers).filter(([, answer]) => answer.trim().length > 0).map(([id, answer]) => [id, { answers: [answer] }]),
    ),
  };
}

export function elicitationResponse(
  action: McpServerElicitationRequestResponse["action"],
  content: Record<string, unknown> | null = null,
): McpServerElicitationRequestResponse {
  return { action, content: action === "accept" ? content as McpServerElicitationRequestResponse["content"] : null, _meta: null };
}

export function approvalKey(requestId: JsonRpcId): string {
  return String(requestId);
}

/** 요청의 번호는 app-server 를 다시 켜면 처음부터 센다. 턴의 id 는 다시 쓰이지 않으므로, 앞 턴의 답이 새 물음에 나오지 않는다. */
export const answerKey = ({ threadId, turnId, itemId, requestId, questions, elicitation }: PendingApproval) =>
  JSON.stringify([threadId, turnId, itemId, requestId, questions, elicitation]);

/**
 * 답하기 전에 다른 대화를 보러 갈 수 있다. 쓰던 답을 이 창의 메모리에만 둔다. 요청이 끝나거나 연결이 끊기면 지운다:
 * 턴이 없는 MCP 요청은 app-server 를 다시 켠 뒤의 다른 요청과 열쇠가 같을 수 있다.
 */
export const keptAnswers = new Map<string, Readonly<Record<string, unknown>>>();
