// ChatGPT host 와 Claude host 의 글을 화면의 말로 보인다 (plan 60 §4.3). code 를 모르거나 값이 빠졌으면 받은 글을 보인다: 승인을 묻는 글에 빈 자리가 있으면 안 된다.
import { entryOf, kernelTextOf } from "../../shared/i18n";

export function hostText(sent: string, own: unknown): string {
  const { code, values } = (own ?? {}) as { code?: unknown; values?: unknown };
  if (typeof code !== "string") return sent;
  const key = `hostText.${code}` as "hostText.host_closing", given: unknown[] = Array.isArray(values) ? values : [];
  const needed = String(entryOf(key)).match(/\{\w\}/g)?.length ?? 0;
  if (given.length !== needed || !given.every((value) => typeof value === "string")) return sent;
  const [a = "", b = ""] = given;
  return kernelTextOf(key, sent, { a, b });
}
