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
  const unknown = { readiness: "unknown", accountMatch: "unknown" } as const;
  if (!value || typeof value !== "object" || Array.isArray(value)) return unknown;
  const body = value as { user?: unknown; accessToken?: unknown; account?: { id?: unknown }; WARNING_BANNER?: unknown };
  // Only the observed empty/banner-only session shapes mean signed out.
  if (Object.keys(body).every(key => key === "WARNING_BANNER")
    && (body.WARNING_BANNER === undefined || typeof body.WARNING_BANNER === "string")) {
    return { readiness: "login_required", accountMatch: "unknown" };
  }
  const hasUser = Boolean(body.user && typeof body.user === "object" && !Array.isArray(body.user));
  const hasToken = typeof body.accessToken === "string" && body.accessToken.length > 0;
  if (!hasUser && !hasToken) return unknown;
  const accountId = body.account?.id;
  if (typeof accountId !== "string" || !accountId) return { readiness: "unknown", accountMatch: "unknown" };
  if (!expected) return { readiness: "ready", accountMatch: "unknown" };
  return { readiness: "ready", accountMatch: accountId === expected ? "match" : "mismatch" };
}
