// 턴이 답 없이 끝났을 때 사람에게 보이는 말과, 초안에 다시 쓸 글이다.
import type { CodexErrorInfo } from "../../shared/protocol/generated/v2/CodexErrorInfo";
import { shownUserText } from "../../shared/agentAnswer";
import { pastedDraft } from "../../shared/appRequest";
import { parseFileMessage } from "./fileAttachment";
import type { TurnView } from "./transcript";

/** "이어서 하기" 가 초안에 넣는 글이다. */
export const CONTINUE_PROMPT = "방금 멈춘 곳부터 이어서 진행해 주세요.";

const CONNECTION = "서버와의 연결이 끊겼습니다. 네트워크를 확인한 뒤 이어서 하세요.";
const BUSY = "서버가 붐빕니다. 잠시 뒤 이어서 하세요.";

/** 뜻이 분명한 오류만 적는다. 다른 오류는 서버의 글만 보인다. */
const PROBLEMS: Readonly<Record<string, string>> = {
  usageLimitExceeded: "사용 한도를 다 썼습니다. 한도가 초기화된 뒤 이어서 하세요.",
  rateLimitExceeded: "짧은 시간에 요청이 너무 많았습니다. 잠시 뒤 이어서 하세요.",
  contextWindowExceeded: "대화가 모델이 읽을 수 있는 길이를 넘었습니다. 문맥을 압축하거나 새 스레드에서 이어 가세요.",
  serverOverloaded: BUSY,
  flexUnavailable: BUSY,
  internalServerError: "서버에 오류가 났습니다. 잠시 뒤 이어서 하세요.",
  modelNotFound: "고른 모델을 쓸 수 없습니다. 입력창에서 다른 모델을 고르세요.",
  unauthorized: "Codex 로그인이 없거나 풀렸습니다. Gateway 를 실행한 컴퓨터에서 Codex 에 로그인하세요.",
  httpConnectionFailed: CONNECTION,
  responseStreamConnectionFailed: CONNECTION,
  responseStreamDisconnected: CONNECTION,
  responseTooManyFailedAttempts: CONNECTION,
};

/** 서버가 HTTP 상태로 거절했으면 네트워크의 문제가 아니다. 로그인하지 않은 Codex 는 `httpConnectionFailed` 와 401 을 보낸다. */
function problemCode(info: CodexErrorInfo | null | undefined): string | undefined {
  const [code, detail] = typeof info === "string" ? [info] : Object.entries(info ?? {})[0] ?? [];
  const status = (detail as { httpStatusCode?: unknown } | null | undefined)?.httpStatusCode;
  if (typeof status !== "number" || status < 400) return code;
  return status === 401 ? "unauthorized" : status === 429 ? "rateLimitExceeded" : status >= 500 ? "internalServerError" : undefined;
}

export const isUnauthorized = (info: CodexErrorInfo | null | undefined): boolean => problemCode(info) === "unauthorized";

export function turnProblem(info: CodexErrorInfo | null | undefined, /** 다 쓴 한도가 풀리는 시각이다. */ release: string | null = null): string | null {
  const code = problemCode(info);
  if (code === "usageLimitExceeded" && release) return `사용 한도를 다 썼습니다. ${release}에 초기화됩니다. 그 뒤에 이어서 하세요.`;
  return code && Object.hasOwn(PROBLEMS, code) ? PROBLEMS[code]! : null;
}

/** 무슨 일인지와, 글이 가지 않았을 때 할 일이다. */
type ChatgptReason = readonly [why: string, then: string];
const CHATGPT_LOGIN: ChatgptReason = ["ChatGPT 로그인이 풀렸습니다.", "ChatGPT 화면에서 로그인한 뒤 다시 보내세요."];
const CHATGPT_ACCOUNT: ChatgptReason = ["ChatGPT 화면의 계정이 이 대화의 계정과 같은지 확인하지 못했습니다.", "ChatGPT 화면의 계정을 확인하세요."];
const CHATGPT_LIMIT: ChatgptReason = ["ChatGPT 의 사용 한도에 닿았습니다.", "한도가 풀린 뒤 다시 보내세요."];

/** 글을 넣기 전에만 나는 이유이다. Gateway 는 이 가운데 일부를 `reported a failure` 로 적는다. */
const CHATGPT_BEFORE_SENDING: Readonly<Record<string, ChatgptReason>> = {
  model_unavailable: ["고른 모델이 ChatGPT 의 모델 목록에 없습니다.", "입력창에서 다른 모델을 고르세요."],
  model_unconfirmed: ["ChatGPT 화면에서 모델이 바뀐 것을 확인하지 못했습니다.", "다시 보내거나 다른 모델을 고르세요."],
  previous_draft_present: ["ChatGPT 화면의 입력창에 쓰던 글이 있습니다.", "그 글을 보내거나 지운 뒤 다시 보내세요."],
  previous_turn_changed: ["ChatGPT 화면에서 이 대화의 앞 글을 찾지 못했습니다.", "ChatGPT 화면을 확인하세요."],
  previous_turn_unknown: ["ChatGPT 화면에서 이 대화의 앞 글을 확인하지 못했습니다.", "ChatGPT 화면을 확인하세요."],
  preflight_unconfirmed: ["ChatGPT 화면이 열리지 않았습니다.", "잠시 뒤 다시 보내세요."],
};

/** ChatGPT 화면이 준 이유이다. 앞의 `chat_` 는 뺀다. 여기에 없는 이유는 서버의 글만 보인다. */
const CHATGPT_REASONS: Readonly<Record<string, ChatgptReason>> = {
  ...CHATGPT_BEFORE_SENDING,
  host_busy: ["ChatGPT 화면이 다른 일을 하는 중입니다.", "끝난 뒤 다시 보내세요."],
  conversation_length: ["ChatGPT 대화가 최대 길이에 닿았습니다.", "새 스레드에서 이어 가세요."],
  message_too_long: ["글이 너무 깁니다.", "나누어 보내세요."],
  cloudflare: ["ChatGPT 화면이 사람인지 묻습니다.", "ChatGPT 화면에서 확인한 뒤 다시 보내세요."],
  manual_action: ["ChatGPT 화면에서 할 일이 있습니다.", "그 일을 마친 뒤 다시 보내세요."],
  login: CHATGPT_LOGIN, login_required: CHATGPT_LOGIN, session_expired: CHATGPT_LOGIN,
  account_unknown: CHATGPT_ACCOUNT, account_mismatch: CHATGPT_ACCOUNT,
  rate_limited: CHATGPT_LIMIT, usage_limit_exceeded: CHATGPT_LIMIT, cooldown: CHATGPT_LIMIT,
};

const NOT_CONNECTED: ChatgptReason = ["Akra 가 이 PC 의 Gateway 에 연결되어 있지 않았습니다.", "연결된 뒤 다시 보내세요."];

/**
 * ChatGPT 대화의 턴이 끝난 이유이다. Gateway 는 정해진 영어 글에 이유의 이름을 넣어 준다 (`chatgpt_shim/turn.rs`).
 * 글이 갔을 수 있으면 다시 보내라고 하지 않는다: 같은 부탁이 두 번 간다.
 */
export function chatgptProblem(message: string | null): { text: string; /** ChatGPT 가 글을 받지 않았다. */ unsent: boolean } | null {
  if (!message) return null;
  const code = /^the (?:delegated )?ChatGPT page [^(]*\((?:chat_)?(\w+)\)/.exec(message)?.[1] ?? "";
  const reason = message.startsWith("no local Desktop connection") ? NOT_CONNECTED
    : /^the (delegated )?ChatGPT (page is signed in to another|page account|account of)/.test(message) ? CHATGPT_ACCOUNT
    : Object.hasOwn(CHATGPT_REASONS, code) ? CHATGPT_REASONS[code]! : [];
  if (message.startsWith("the ChatGPT page did not send the message") || message.endsWith("Nothing was sent.") || Object.hasOwn(CHATGPT_BEFORE_SENDING, code)) {
    return { text: ["ChatGPT 에 보내지 않았습니다.", ...reason].join(" "), unsent: true };
  }
  const lead = message.startsWith("the ChatGPT page could not be recovered") ? "답을 끝까지 읽지 못했습니다."
    : message.startsWith("the ChatGPT page reported a failure") ? "ChatGPT 가 답을 마치지 못했습니다." : null;
  return lead && { text: [lead, ...reason.slice(0, 1), "글은 갔을 수 있습니다. 다시 보내기 전에 ChatGPT 에서 확인하세요."].join(" "), unsent: false };
}

/** 이 턴에 보낸 이미지의 data URL 이다. 초안에 다시 붙일 때 쓴다. 파일로 보낸 이미지는 경로만 알므로 뺀다. */
export function turnImages(turn: Pick<TurnView, "items">): string[] {
  return turn.items.flatMap((item) => item.type === "userMessage"
    ? item.content.flatMap((input) => input.type === "image" && "url" in input && input.url?.startsWith("data:image/") ? [input.url] : []) : []);
}

/** 이 턴에 사람이 쓴 글이다. 이미지, 붙인 파일, 보던 위치는 뺀다: 초안의 글로 넣으면 옛 내용이 확인 없이 다시 간다. */
export function turnInput(turn: Pick<TurnView, "items">): string {
  const written = (text: string) => (parseFileMessage(text)?.instruction ?? pastedDraft(text) ?? shownUserText(text)).trim();
  return turn.items
    .flatMap((item) => item.type === "userMessage" ? [written(item.content.flatMap((input) => input.type === "text" ? [input.text] : []).join("\n"))] : [])
    .filter(Boolean).join("\n\n");
}
