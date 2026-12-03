import { session } from "electron";

import type { ChatPageStatus } from "./delegatedChatDriver";
import { DELEGATED_CHAT_PARTITION, DELEGATED_CHAT_URL } from "./delegatedChatWindow";

export async function chatAccountStatus(expected?: string): Promise<ChatPageStatus> {
  // Compare the selected web workspace account with the Gateway-supplied
  // account. The response may contain credentials. Keep it in main and
  // return only fixed values. A changed schema always closes the send gate.
  const browser = session.fromPartition(DELEGATED_CHAT_PARTITION);
  const response = await browser.fetch(new URL("/api/auth/session", DELEGATED_CHAT_URL).href, {
    credentials: "include",
    redirect: "error",
    cache: "no-store",
    signal: AbortSignal.timeout(1_500),
  });
  if (response.status === 401) return { readiness: "login_required", accountMatch: "unknown" };
  if (!response.ok || !response.headers.get("content-type")?.startsWith("application/json")) {
    return { readiness: "unknown", accountMatch: "unknown" };
  }
  return readChatSession(await response.json(), expected);
}

/** A signed-out browser gets 200 with no `user` and no `accessToken`, not 401. */
export function readChatSession(value: unknown, expected?: string): ChatPageStatus {
  const body = value as { user?: unknown; accessToken?: unknown; account?: { id?: unknown } } | null;
  if (body && typeof body === "object" && body.user === undefined && body.accessToken === undefined) {
    return { readiness: "login_required", accountMatch: "unknown" };
  }
  const accountId = body?.account?.id;
  if (typeof accountId !== "string" || !accountId) return { readiness: "unknown", accountMatch: "unknown" };
  if (!expected) return { readiness: "ready", accountMatch: "unknown" };
  return { readiness: "ready", accountMatch: accountId === expected ? "match" : "mismatch" };
}
