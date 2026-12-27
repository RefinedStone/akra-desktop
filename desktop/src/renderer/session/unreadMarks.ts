// 읽지 않음 표시를 이 PC 에 남긴다. 사용자가 나중에 보려고 직접 붙인 것과 Claude 대화의 것은 다른 기록에 없다.
import type { DesktopStore } from "./desktopStore";

const LIMIT = 500;

const ids = (value: unknown): string[] => Array.isArray(value) ? value.filter((id): id is string => typeof id === "string") : [];

/** 지난번의 표시를 되돌리고, 바뀔 때마다 적는다. 접속하기 전에 부른다. 끄는 함수를 돌려준다. */
export function keepUnread(store: DesktopStore, name: "codex" | "claude"): () => void {
  const key = `akra.desktop.unread.${name}`;
  try {
    const saved = JSON.parse(localStorage.getItem(key) ?? "{}") as { unread?: unknown; receipts?: unknown } | null;
    store.setState({ unreadThreadIds: ids(saved?.unread), receiptUnreadIds: ids(saved?.receipts) });
  } catch { /* 읽지 못하면 표시 없이 시작한다. */ }
  return store.subscribe(({ unreadThreadIds, receiptUnreadIds }, before) => {
    if (unreadThreadIds === before.unreadThreadIds && receiptUnreadIds === before.receiptUnreadIds) return;
    // 읽은 대화도 receiptUnreadIds 에 남아 있다. 남길 표시의 것만 적어야 구별이 잘리지 않는다.
    const unread = unreadThreadIds.slice(-LIMIT), kept = new Set(unread);
    try {
      localStorage.setItem(key, JSON.stringify({ unread, receipts: receiptUnreadIds.filter((id) => kept.has(id)) }));
    } catch { /* 저장하지 못하면 이번에만 보인다. */ }
  });
}
