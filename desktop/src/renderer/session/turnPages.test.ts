import { expect, it } from "vitest";

import type { TurnView } from "../conversation/transcript";
import { JsonRpcError } from "../rpc/jsonRpcClient";
import { readThreadImage, readTurns } from "./turnPages";

type Call = [method: string, params: Record<string, unknown>];
const answer = (id: string) => ({ type: "agentMessage", id, text: id });
const shell = (id: string, more: object = {}) => ({ id, status: "completed", durationMs: 5, itemsView: "notLoaded", items: [], ...more });

/** 턴마다 아이템을 두 개씩 준다. */
function server(turns: { id: string }[], items: Record<string, { id: string }[]>, more: (call: Call) => unknown = () => undefined) {
  const calls: Call[] = [];
  const request = async <T>(method: string, params: unknown) => {
    const call = [method, params as Record<string, unknown>] as Call;
    calls.push(call);
    const other = more(call);
    if (other instanceof Error) throw other;
    if (other !== undefined) return other as T;
    if (method === "thread/turns/list") return { data: turns, nextCursor: "older", backwardsCursor: null } as T;
    const all = items[call[1].turnId as string]!, cursor = call[1].cursor as string | { itemId: string } | undefined;
    const from = typeof cursor === "object" ? all.findIndex(({ id }) => id === cursor.itemId) + 1 : Number(cursor ?? 0);
    return { data: all.slice(from, from + 2).map((item) => ({ turnId: call[1].turnId, item })), nextCursor: from + 2 < all.length ? String(from + 2) : null, backwardsCursor: null } as T;
  };
  return { calls, request };
}
const always = () => true;

it("reads the items of each turn page by page, without the images", async () => {
  const { calls, request } = server([shell("b"), shell("a")], { a: [answer("a1")], b: ["b1", "b2", "b3"].map(answer) });
  const page = await readTurns(request, { threadId: "t", limit: 10, cursor: "from" }, always);
  expect(page.nextCursor).toBe("older");
  expect(page.data.map(({ items }) => items.map(({ id }) => id))).toEqual([["b1", "b2", "b3"], ["a1"]]);
  expect(calls[0]).toEqual(["thread/turns/list", { threadId: "t", limit: 10, sortDirection: "desc", cursor: "from", itemsView: "notLoaded" }]);
  expect(calls.slice(1).every(([, params]) => params.deferImages === true)).toBe(true);
});

it("reads only the new items of a turn that still runs, and the whole turn when it ended", async () => {
  const known = { id: "b", status: "interrupted", durationMs: null, items: [answer("b1"), answer("b2")] } as unknown as TurnView;
  const items = { b: ["b1", "b2", "b3"].map(answer) };
  const running = server([shell("b", { status: "interrupted", durationMs: null })], items);
  expect((await readTurns(running.request, { threadId: "t", limit: 2 }, always, known)).data[0]!.items.map(({ id }) => id)).toEqual(["b1", "b2", "b3"]);
  expect(running.calls).toHaveLength(2);
  expect(running.calls[1]![1].cursor).toEqual({ type: "item", itemId: "b2" });
  const ended = server([shell("b")], items);
  expect((await readTurns(ended.request, { threadId: "t", limit: 2 }, always, known)).data[0]!.items).toHaveLength(3);
  expect(ended.calls[1]![1].cursor).toBeUndefined();
});

it("stops when the person left the conversation", async () => {
  const { calls, request } = server([shell("b"), shell("a")], { a: [answer("a1")], b: ["b1", "b2", "b3"].map(answer) });
  await readTurns(request, { threadId: "t", limit: 10 }, () => calls.length < 2);
  expect(calls.map(([method, params]) => params.turnId ?? method)).toEqual(["thread/turns/list", "b"]);
});

it("takes the items that a server sends with the turns, and asks for full turns when it has no items to page", async () => {
  const whole = server([{ ...shell("a"), itemsView: "full", items: [answer("a1")] } as never], {});
  expect((await readTurns(whole.request, { threadId: "t", limit: 10 }, always)).data[0]!.items).toHaveLength(1);
  expect(whole.calls).toHaveLength(1);
  for (const refused of ["thread/items/list", "notLoaded"]) {
    const old = server([shell("a")], {}, ([method, params]) => [method, params.itemsView].includes(refused) ? new JsonRpcError(-32600, "not supported")
      : params.itemsView === "full" ? { data: [{ id: "a", items: [answer("a1")] }], nextCursor: null } : undefined);
    expect((await readTurns(old.request, { threadId: "t", limit: 10 }, always)).data[0]!.items).toHaveLength(1);
  }
  const lost = server([shell("a")], {}, ([method]) => method === "thread/items/list" ? new Error("Gateway 접속이 끊겼습니다.") : undefined);
  await expect(readTurns(lost.request, { threadId: "t", limit: 10 }, always)).rejects.toThrow("끊겼습니다");
});

it("puts the images that the person sent back into the message", async () => {
  const imageRef = { turnId: "a", itemId: "u", index: 1, width: 1, height: 1, sourceKey: "c:0" };
  const item = { type: "userMessage", id: "u", content: [{ type: "text", text: "보세요", text_elements: [] }, { type: "image", imageRef, detail: null }, { type: "image", imageRef: { ...imageRef, index: 2 }, detail: null }] };
  const { calls, request } = server([shell("a")], { a: [item] }, ([method, params]) => method !== "thread/images/read" ? undefined
    : params.index === 1 ? { url: "data:image/png;base64,AAAA" } : new JsonRpcError(-32600, "image is unavailable"));
  const page = await readTurns(request, { threadId: "t", limit: 10 }, always);
  expect(page.data[0]!.items[0]).toMatchObject({ content: [{ text: "보세요" }, { type: "image", url: "data:image/png;base64,AAAA" }, { type: "text", text: "(보낸 그림을 읽지 못했습니다)" }] });
  expect(calls[2]).toEqual(["thread/images/read", { threadId: "t", turnId: "a", itemId: "u", index: 1, sourceKey: "c:0" }]);
  expect(await readThreadImage(async <T>() => ({ result: "iVBO" }) as T, "t", imageRef)).toBe("data:image/png;base64,iVBO");
});
