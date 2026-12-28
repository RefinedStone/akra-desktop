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
    try {
      const saved = parse(localStorage.getItem(key));
      const mine = new Set([...before.unreadThreadIds, ...unreadThreadIds]);
      const unread = [...saved.unread.filter((id) => !mine.has(id)), ...unreadThreadIds].slice(-LIMIT);
      // 읽은 대화도 receiptUnreadIds 에 남아 있다. 남길 표시의 것만 적어야 구별이 잘리지 않는다.
      const receipts = unread.filter((id) => (mine.has(id) ? receiptUnreadIds : saved.receipts).includes(id));
      localStorage.setItem(key, JSON.stringify({ unread, receipts }));
    } catch { /* 저장하지 못하면 이번에만 보인다. */ }
  });
  const receive = (event: StorageEvent) => {
    if (event.key !== key) return;
    const before = parse(event.oldValue), after = parse(event.newValue);
    // 늦게 온 이벤트이다. 그 뒤에 이 창이 다시 붙인 표시는 저장소에 있다.
    const stored = parse(localStorage.getItem(key));
    receiving = true;
    store.setState((state) => {
      const watched = state.threadVisible ? state.openThreadId : null;
      const kept = state.unreadThreadIds.filter((id) => after.unread.includes(id) || stored.unread.includes(id) || !before.unread.includes(id));
      // 이 창이 보이고 있는 대화의 답은 여기서 읽었다. 사람이 붙인 표시는 받는다. 자동 표시를 사람의 것으로 바꾼 때에도 그렇다.
      const added = after.unread.filter((id) => !kept.includes(id) && (after.receipts.includes(id)
        ? !before.unread.includes(id) && id !== watched : !before.unread.includes(id) || before.receipts.includes(id)));
      return { unreadThreadIds: [...kept, ...added],
        receiptUnreadIds: [...state.receiptUnreadIds.filter((id) => !after.unread.includes(id)), ...after.receipts] };
    });
    receiving = false;
  };
  window.addEventListener("storage", receive);
  return () => { stop(); window.removeEventListener("storage", receive); };
}
