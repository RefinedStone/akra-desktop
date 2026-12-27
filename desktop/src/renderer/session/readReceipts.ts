// Codex 가 대화마다 저장하는 읽음 기록이다. Codex 앱과 같은 저장소라서, 그쪽에서 읽은 대화는 여기서도 읽은 것이다.
// 여기서 읽은 대화는 실험 API 접속으로 그 기록에 적는다(`markSeen`). 적지 못하는 Codex 도 있으므로 그때의 revision 을 이 PC 에도 적어 둔다.
// 새 결과가 나오거나 그쪽에서 읽지 않음으로 표시하면 revision 이 바뀐다.

/** 생성한 타입에는 없다. 옛 Codex 는 주지 않는다. */
export interface ReadState { firstUnread: unknown; revision: string }

const SEEN_KEY = "akra.desktop.readRevisions";
const SEEN_LIMIT = 500;

function seenRevisions(): Record<string, string> {
  try {
    const saved: unknown = JSON.parse(localStorage.getItem(SEEN_KEY) ?? "{}");
    return saved && typeof saved === "object" ? saved as Record<string, string> : {};
  } catch {
    return {};
  }
}

export class ReadReceipts {
  /** 이 서버가 읽음 기록을 준다. */
  known = false;

  /** 목록과 함께 온 기록을 읽지 않은 대화와 읽은 대화로 나눈다. 목록에 없는 대화는 어느 쪽도 아니다. */
  changes(states: Readonly<Record<string, ReadState>> | null | undefined): { unread: string[]; read: string[] } {
    const unread: string[] = [], read: string[] = [];
    if (!states) return { unread, read };
    this.known = true;
    const seen = seenRevisions();
    for (const [threadId, { firstUnread, revision }] of Object.entries(states)) {
      (firstUnread !== null && seen[threadId] !== revision ? unread : read).push(threadId);
    }
    return { unread, read };
  }

  /** 사용자가 다시 읽지 않음으로 표시했다. 전에 여기서 본 것으로 치지 않는다. */
  forget(threadId: string): void {
    const { [threadId]: seen, ...others } = seenRevisions();
    if (seen === undefined) return;
    try { localStorage.setItem(SEEN_KEY, JSON.stringify(others)); } catch { /* 다음 목록에서 읽은 것으로 보인다. */ }
  }

  /** 사용자가 여기서 본 대화이다. 다음 목록에서 같은 revision 이면 읽은 것으로 본다. */
  seen(threadId: string, revision: string): void {
    const { [threadId]: _old, ...others } = seenRevisions();
    try { localStorage.setItem(SEEN_KEY, JSON.stringify(Object.fromEntries([...Object.entries(others), [threadId, revision]].slice(-SEEN_LIMIT)))); } catch { /* 다시 켜면 읽지 않음으로 보인다. */ }
  }
}
