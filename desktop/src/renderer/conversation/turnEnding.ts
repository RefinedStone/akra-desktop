// 턴이 답 없이 끝났을 때 사람에게 보이는 말과, 초안에 다시 쓸 글이다.
import { t } from "../../shared/i18n";
import type { CodexErrorInfo } from "../../shared/protocol/generated/v2/CodexErrorInfo";
import { shownUserText } from "../../shared/agentAnswer";
import { pastedDraft } from "../../shared/appRequest";
import { parseFileMessage } from "./fileAttachment";
import type { TurnView } from "./transcript";

/** "이어서 하기" 가 초안에 넣는 글이다. */
export const CONTINUE_PROMPT = t("conversation.draftContinue");

const CONNECTION = t("conversation.problemConnection");
const BUSY = t("conversation.problemBusy");

/** 뜻이 분명한 오류만 적는다. 다른 오류는 서버의 글만 보인다. */
const PROBLEMS: Readonly<Record<string, string>> = {
  usageLimitExceeded: t("conversation.problemLimit"),
  rateLimitExceeded: t("conversation.problemRate"),
  contextWindowExceeded: t("conversation.problemContext"),
  serverOverloaded: BUSY,
  flexUnavailable: BUSY,
  internalServerError: t("conversation.problemServer"),
  modelNotFound: t("conversation.problemModel"),
  unauthorized: t("conversation.problemLogin"),
  cyberPolicy: t("conversation.problemSafety"),
  bioPolicy: t("conversation.problemSafety"),
  httpConnectionFailed: CONNECTION,
  responseStreamConnectionFailed: CONNECTION,
  responseStreamDisconnected: CONNECTION,
  responseTooManyFailedAttempts: CONNECTION,
};

/** 서버가 갈래 없이(`other`) 보내는 오류 가운데 뜻이 분명한 글이다. */
const PROBLEM_TEXTS: readonly (readonly [RegExp, string])[] = [
  [/model is not supported when using Codex/, t("conversation.problemModel")],
  [/model requires a newer version of Codex/, t("conversation.problemOldCodex")],
  [/encrypted content .*could not be verified/, t("conversation.problemEncrypted")],
];

/** 서버가 JSON 으로 보낸 오류에서 사람이 읽을 글만 꺼낸다. 앞에 붙은 말은 둔다. JSON 안에 JSON 이 또 있을 수 있다. */
export function serverMessage(message: string): string {
  const at = message.indexOf("{");
  if (at < 0) return message;
  try {
    const { error, message: own, detail } = JSON.parse(message.slice(at)) as { error?: { message?: unknown } | string; message?: unknown; detail?: unknown };
    const inner = [typeof error === "object" ? error?.message : undefined, own, detail, error].find((text) => typeof text === "string" && text !== "") as string | undefined;
    return inner === undefined ? message : message.slice(0, at) + serverMessage(inner);
  } catch {
    return message;
  }
}

/** 서버가 HTTP 상태로 거절했으면 네트워크의 문제가 아니다. 로그인하지 않은 Codex 는 `httpConnectionFailed` 와 401 을 보낸다. */
function problemCode(info: CodexErrorInfo | null | undefined): string | undefined {
  const [code, detail] = typeof info === "string" ? [info] : Object.entries(info ?? {})[0] ?? [];
  const status = (detail as { httpStatusCode?: unknown } | null | undefined)?.httpStatusCode;
  if (typeof status !== "number" || status < 400) return code;
  return status === 401 ? "unauthorized" : status === 429 ? "rateLimitExceeded" : status >= 500 ? "internalServerError" : undefined;
}

export const isUnauthorized = (info: CodexErrorInfo | null | undefined): boolean => problemCode(info) === "unauthorized";

export function turnProblem(info: CodexErrorInfo | null | undefined, /** 다 쓴 한도가 풀리는 시각이다. */ release: string | null = null, message: string | null = null): string | null {
  const code = problemCode(info);
  if (code === "usageLimitExceeded" && release) return t("conversation.problemLimitUntil", { time: release });
  if (code && Object.hasOwn(PROBLEMS, code)) return PROBLEMS[code]!;
  const shown = message === null ? "" : serverMessage(message);
  return PROBLEM_TEXTS.find(([text]) => text.test(shown))?.[1] ?? null;
}

/** 무슨 일인지와, 글이 가지 않았을 때 할 일이다. */
type ChatgptReason = readonly [why: string, then: string];
const CHATGPT_LOGIN: ChatgptReason = [t("conversation.chatgptLogin"), t("conversation.chatgptLoginThen")];
const CHATGPT_ACCOUNT: ChatgptReason = [t("conversation.chatgptAccount"), t("conversation.chatgptAccountThen")];
const CHATGPT_LIMIT: ChatgptReason = [t("conversation.chatgptLimit"), t("conversation.chatgptLimitThen")];

/** 글을 넣기 전에만 나는 이유이다. Gateway 는 이 가운데 일부를 `reported a failure` 로 적는다. */
const CHATGPT_BEFORE_SENDING: Readonly<Record<string, ChatgptReason>> = {
  model_unavailable: [t("conversation.chatgptModelMissing"), t("conversation.chatgptModelMissingThen")],
  model_unconfirmed: [t("conversation.chatgptModel"), t("conversation.chatgptModelThen")],
  previous_draft_present: [t("conversation.chatgptDraft"), t("conversation.chatgptDraftThen")],
  previous_turn_changed: [t("conversation.chatgptTurnChanged"), t("conversation.chatgptLook")],
  previous_turn_unknown: [t("conversation.chatgptTurnUnknown"), t("conversation.chatgptLook")],
  preflight_unconfirmed: [t("conversation.chatgptNotOpened"), t("conversation.chatgptSoon")],
};

/** ChatGPT 화면이 준 이유이다. 앞의 `chat_` 는 뺀다. 여기에 없는 이유는 서버의 글만 보인다. */
const CHATGPT_REASONS: Readonly<Record<string, ChatgptReason>> = {
  ...CHATGPT_BEFORE_SENDING,
  host_busy: [t("conversation.chatgptBusy"), t("conversation.chatgptBusyThen")],
  conversation_length: [t("conversation.chatgptLength"), t("conversation.chatgptLengthThen")],
  message_too_long: [t("conversation.chatgptTooLong"), t("conversation.chatgptTooLongThen")],
  cloudflare: [t("conversation.chatgptHuman"), t("conversation.chatgptHumanThen")],
  manual_action: [t("conversation.chatgptManual"), t("conversation.chatgptManualThen")],
  login: CHATGPT_LOGIN, login_required: CHATGPT_LOGIN, session_expired: CHATGPT_LOGIN,
  account_unknown: CHATGPT_ACCOUNT, account_mismatch: CHATGPT_ACCOUNT,
  rate_limited: CHATGPT_LIMIT, usage_limit_exceeded: CHATGPT_LIMIT, cooldown: CHATGPT_LIMIT,
};

const NOT_CONNECTED: ChatgptReason = [t("conversation.chatgptOffline"), t("conversation.chatgptOfflineThen")];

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
    return { text: [t("conversation.chatgptUnsent"), ...reason].join(" "), unsent: true };
  }
  const lead = message.startsWith("the ChatGPT page could not be recovered") ? t("conversation.chatgptCut")
    : message.startsWith("the ChatGPT page reported a failure") ? t("conversation.chatgptUnfinished") : null;
  return lead === null ? null : { text: [lead, ...reason.slice(0, 1), t("conversation.chatgptMaybeSent")].join(" "), unsent: false };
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
