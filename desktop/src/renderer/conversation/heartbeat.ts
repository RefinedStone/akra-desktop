// Codex 앱이 예약한 때에 스스로 시작하는 턴(heartbeat)이다. 사람의 글이 없고, 부탁과 답이 XML 모양의 글로 온다.
import type { ThreadItem } from "../../shared/protocol/generated/v2/ThreadItem";

export const HEARTBEAT_LABEL = "예약된 부탁";

/** 예약할 때 적어 둔 부탁이다. 예약으로 시작한 턴의 첫 아이템이 아니면 null 이다. */
export function heartbeatRequest(item: ThreadItem): string | null {
  if (item.type !== "functionCallOutput" || item.name !== "automation_run" || typeof item.output !== "string") return null;
  return /^\s*<heartbeat>[\s\S]*?<instructions>([\s\S]*)<\/instructions>\s*<\/heartbeat>\s*$/.exec(item.output)?.[1]?.trim() || null;
}

/** 예약으로 시작한 턴(`items`)의 답에서 사람에게 하는 말만 남긴다. 다른 턴의 답은 이 모양을 설명하는 글이므로 그대로 둔다. */
export function withoutHeartbeat(text: string, items: readonly ThreadItem[]): string {
  if (!text.includes("</heartbeat>") || !items.some((item) => heartbeatRequest(item) !== null)) return text;
  const [, before = "", message = ""] = /^([\s\S]*?)<heartbeat>\s*<automation_id>[^<]*<\/automation_id>\s*<decision>[^<]*<\/decision>\s*<message>([\s\S]*)<\/message>\s*<\/heartbeat>\s*$/.exec(text) ?? [];
  return [before.trim(), message.trim()].filter(Boolean).join("\n\n") || text;
}
