// 읽지 않음 표시를 이 PC 에 남긴다. 사용자가 나중에 보려고 직접 붙인 것과 Claude 대화의 것은 다른 기록에 없다.
// 창마다 목록을 따로 들고 있으므로 바뀐 것만 주고받는다. 목록을 통째로 적으면 다른 창이 붙인 표시가 없어진다.
import type { DesktopStore } from "./desktopStore";

const LIMIT = 500;

const ids = (value: unknown): string[] => Array.isArray(value) ? value.filter((id): id is string => typeof id === "string") : [];

function parse(text: string | null): { unread: string[]; receipts: string[] } {
  try {
    const saved = JSON.parse(text ?? "{}") as { unread?: unknown; receipts?: unknown } | null;
    return { unread: ids(saved?.unread), receipts: ids(saved?.receipts) };
  } catch { return { unread: [], receipts: [] }; }
}

/** 읽지 않은 대화마다, 사람이 붙인 것이 아니면 true 이다. */
function marks(unread: readonly string[], receipts: readonly string[]): Map<string, boolean> {
  const own = new Set(receipts);
  return new Map(unread.map((id) => [id, own.has(id)]));
}

/** 지난번의 표시를 되돌리고, 바뀔 때마다 적고, 다른 창이 바꾼 것을 받는다. 접속하기 전에 부른다. 끄는 함수를 돌려준다. */
export function keepUnread(store: DesktopStore, name: "codex" | "claude"): () => void {
  const key = `akra.desktop.unread.${name}`;
  try {
    const { unread, receipts } = parse(localStorage.getItem(key));
    store.setState({ unreadThreadIds: unread, receiptUnreadIds: receipts });
  } catch { /* 읽지 못하면 표시 없이 시작한다. */ }
  // 받은 것을 다시 적지 않는다. 두 창이 끝없이 주고받지 않게 한다.
  let receiving = false;
  const stop = store.subscribe(({ unreadThreadIds, receiptUnreadIds }, before) => {
    if (receiving || (unreadThreadIds === before.unreadThreadIds && receiptUnreadIds === before.receiptUnreadIds)) return;
    const was = marks(before.unreadThreadIds, before.receiptUnreadIds), now = marks(unreadThreadIds, receiptUnreadIds);
    const changed = (id: string) => was.get(id) !== now.get(id);
    try {
      const saved = parse(localStorage.getItem(key));
      const kept = marks(saved.unread, saved.receipts);
      // 바뀌지 않은 표시는 저장소의 것을 따른다. 다른 창이 지운 것을 아직 듣지 못했을 수 있다.
      const unread = [...saved.unread.filter((id) => !changed(id)), ...unreadThreadIds.filter(changed)].slice(-LIMIT);
      const receipts = unread.filter((id) => (changed(id) ? now : kept).get(id));
      localStorage.setItem(key, JSON.stringify({ unread, receipts }));
    } catch { /* 저장하지 못하면 이번에만 보인다. */ }
  });
  /** 이 창이 보이던 대화에 다른 창이 붙인 자동 표시이다. 그 답은 여기서 읽었으므로, 다른 대화로 옮긴 뒤에도 받지 않는다. */
  const seenHere = new Set<string>();
  const receive = (event: StorageEvent) => {
    if (event.key !== key) return;
    // 이벤트는 늦게 올 수 있다. 그 뒤에 이 창이 붙이거나 지운 것까지 담은 저장소의 지금 값을 받는다.
    const { unread, receipts } = parse(localStorage.getItem(key));
    const { threadVisible, openThreadId, unreadThreadIds, receiptUnreadIds } = store.getState();
    for (const id of seenHere) if (!receipts.includes(id)) seenHere.delete(id);
    if (threadVisible && openThreadId && receipts.includes(openThreadId)) seenHere.add(openThreadId);
    receiving = true;
    store.setState({ unreadThreadIds: unread.filter((id) => !seenHere.has(id) || unreadThreadIds.includes(id)),
      receiptUnreadIds: [...receiptUnreadIds.filter((id) => !unread.includes(id)), ...receipts] });
    receiving = false;
  };
  window.addEventListener("storage", receive);
  return () => { stop(); window.removeEventListener("storage", receive); };
}
