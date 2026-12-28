// ChatGPT host 와 Claude host 의 글을 화면의 말로 보인다 (plan 60 §4.3). code 가 없거나 모르는 code 이면 받은 글을 보인다.
import { kernelTextOf } from "../../shared/i18n";

export function hostText(sent: string, own: unknown): string {
  const { code, values } = (own ?? {}) as { code?: unknown; values?: unknown };
  if (typeof code !== "string") return sent;
  const [a = "", b = ""] = Array.isArray(values) ? values.map(String) : [];
  return kernelTextOf(`hostText.${code}` as "hostText.host_closing", sent, { a, b });
}
