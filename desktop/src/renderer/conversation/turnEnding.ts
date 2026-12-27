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
