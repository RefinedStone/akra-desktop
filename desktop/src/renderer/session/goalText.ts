// 목표의 까닭, 기록, 명령 오류를 화면의 말로 보인다 (plan 60 §4.3). 옛 Gateway 의 글과 모르는 code 는 받은 그대로 보인다.
import { kernelTextOf } from "../../shared/i18n";
import { JsonRpcError } from "../rpc/jsonRpcClient";

/** 커널이 보낸 글과 그 code 이다. 값도 커널의 글일 수 있다. */
export function goalText(sent: string, own: unknown): string {
  const { code, values } = (own ?? {}) as { code?: unknown; values?: unknown };
  if (typeof code !== "string") return sent;
  const [a = "", b = ""] = (Array.isArray(values) ? values : []).map((value: { text?: unknown } | null) =>
    goalText(typeof value?.text === "string" ? value.text : "", value));
  return kernelTextOf(`goalText.${code}` as "goalText.goal_added", sent, { a, b });
}

/** 목표 요청의 오류이다. 다른 오류는 그대로이다. */
export function goalError(error: unknown): unknown {
  if (!(error instanceof JsonRpcError)) return error;
  const own = (error.data as { goalText?: unknown } | null | undefined)?.goalText;
  return own ? new JsonRpcError(error.code, goalText(error.message, own), error.data) : error;
}
