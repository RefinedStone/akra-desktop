// 대화의 기록을 읽는다. 턴과 아이템을 따로 읽고 그림은 번호만 받는다. 한 번에 받으면 그림이 많은 턴 하나가 수백 MB 가 되어
// 접속이 끊기고, Codex 서버는 그 크기의 세 배에 가까운 메모리를 쓴다.
import { t } from "../../shared/i18n";
import type { ThreadItem } from "../../shared/protocol/generated/v2/ThreadItem";
import type { ThreadItemsListCursor } from "../../shared/protocol/generated/v2/ThreadItemsListCursor";
import type { ThreadItemsListResponse } from "../../shared/protocol/generated/v2/ThreadItemsListResponse";
import type { ThreadTurnsListResponse } from "../../shared/protocol/generated/v2/ThreadTurnsListResponse";
import type { Turn } from "../../shared/protocol/generated/v2/Turn";
import type { TurnItemsView } from "../../shared/protocol/generated/v2/TurnItemsView";
import type { UserInput } from "../../shared/protocol/generated/v2/UserInput";
import type { TurnView } from "../conversation/transcript";
import { JsonRpcError } from "../rpc/jsonRpcClient";

/** 그림 대신 받은 번호이다. 실험 API 의 것이라서 생성한 타입에 없다. */
export interface ThreadImageRef {
  turnId: string;
  itemId: string;
  index: number;
  width: number | null;
  height: number | null;
  sourceKey: string | null;
}

export interface TurnPageParams { threadId: string; limit: number; cursor?: string }

type Request = <T>(method: string, params: unknown) => Promise<T>;

const ITEMS_PER_PAGE = 100;

/** 번호가 가리키는 그림을 `data:` 주소로 읽는다. */
export async function readThreadImage(request: Request, threadId: string, { turnId, itemId, index, sourceKey }: ThreadImageRef): Promise<string> {
  const image = await request<{ url: string } | { result: string }>("thread/images/read", { threadId, turnId, itemId, index, ...(sourceKey ? { sourceKey } : {}) });
  if ("url" in image) return image.url;
  // 형식은 브라우저가 내용에서 읽는다.
  return image.result.startsWith("data:") ? image.result : `data:image/png;base64,${image.result}`;
}

/** 사용자가 보낸 그림은 적고 작다. 다시 보내기와 고쳐 쓰기가 쓰므로 바로 되돌린다. */
async function withSentImages(request: Request, threadId: string, item: ThreadItem & { type: "userMessage" }, wanted: () => boolean): Promise<ThreadItem> {
  const content: UserInput[] = [];
  for (const part of item.content) {
    const ref = (part as { imageRef?: ThreadImageRef }).imageRef;
    if (!ref || !wanted()) { content.push(part); continue; }
    try { content.push({ type: "image", url: await readThreadImage(request, threadId, ref) }); }
    catch (error) {
      if (!(error instanceof JsonRpcError)) throw error;
      content.push({ type: "text", text: t("session.imageUnreadable"), text_elements: [] });
    }
  }
  return { ...item, content };
}

async function readItems(request: Request, threadId: string, turnId: string, wanted: () => boolean, after?: string): Promise<ThreadItem[]> {
  const items: ThreadItem[] = [];
  let cursor: ThreadItemsListCursor | null | undefined = after ? { type: "item", itemId: after } : undefined;
  while (cursor !== null && wanted()) {
    const page: ThreadItemsListResponse = await request("thread/items/list", { threadId, turnId, limit: ITEMS_PER_PAGE, deferImages: true, ...(cursor ? { cursor } : {}) });
    for (const { item } of page.data) items.push(item.type === "userMessage" ? await withSentImages(request, threadId, item, wanted) : item);
    cursor = page.nextCursor;
  }
  return items;
}

/**
 * 최신순으로 턴의 한 쪽을 읽는다. `wanted` 가 거짓이 되면 더 읽지 않는다. `known` 은 이미 읽은 마지막 턴이다. 그 턴이 아직
 * 그대로이면 새 아이템만 읽는다: Codex 는 끝난 아이템만 기록하고, 기록한 것을 고치지 않는다.
 */
export async function readTurns(request: Request, params: TurnPageParams, wanted: () => boolean, known?: TurnView): Promise<ThreadTurnsListResponse> {
  const { threadId } = params;
  const list = (itemsView: TurnItemsView) => request<ThreadTurnsListResponse>("thread/turns/list", { ...params, sortDirection: "desc", itemsView });
  try {
    const page = await list("notLoaded");
    if (page.data.every((turn) => turn.itemsView !== "notLoaded")) return page;
    const data: Turn[] = [];
    for (const turn of page.data) {
      const last = known?.id === turn.id && known.status === turn.status && known.durationMs === (turn.durationMs ?? null) ? known.items.at(-1) : undefined;
      const items = await readItems(request, threadId, turn.id, wanted, last?.id);
      data.push({ ...turn, itemsView: "full", items: last ? [...known!.items, ...items] : items });
    }
    return { ...page, data };
  } catch (error) {
    // 옛 방식의 기록과 옛 Codex 는 아이템을 따로 주지 않는다.
    if (!(error instanceof JsonRpcError)) throw error;
    return list("full");
  }
}
