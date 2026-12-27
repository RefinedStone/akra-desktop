import { describe, expect, it, vi } from "vitest";
import { JsonRpcError } from "../rpc/jsonRpcClient";
import { GOAL_WORK_IN_PROGRESS } from "./goalControl";
import { NextTurnQueue, type PreparedAttachment } from "./nextTurnQueue";

const thread = "thread";
const completed = "previous";
const preparation = () => ({
  wire: "frozen", beforeSend: vi.fn(), accepted: vi.fn(), failed: vi.fn(),
});

it("gives back only the text that was not sent", async () => {
  const send = vi.fn().mockRejectedValueOnce(new Error("connection lost"));
  const queue = new NextTurnQueue(send, () => true);
  queue.enqueue(thread, "in doubt", null);
  await vi.waitFor(() => expect(queue.snapshot(thread).items[0]?.state).toBe("unknown"));
  queue.enqueue(thread, "first", null, undefined, ["data:image/png;base64,aGk="]);
  queue.enqueue("other", "second", "turn");
  queue.enqueue("other", "third", "turn", undefined, ["data:image/png;base64,aGk="]);
  queue.enqueue("other", "fourth", "turn");
  for (const [index, text] of ["second, changed", "", ""].entries()) queue.setEditing("other", queue.snapshot("other").items[index]!.id, text);
  expect(queue.takeQueued()).toEqual([{ threadId: thread, text: "first", images: ["data:image/png;base64,aGk="] }, { threadId: "other", text: "second, changed", images: [] },
    { threadId: "other", text: "", images: ["data:image/png;base64,aGk="] }, { threadId: "other", text: "fourth", images: [] }]);
  expect(queue.takeQueued()).toEqual([]);
  expect(queue.reservationCount()).toBe(0);
  expect(queue.snapshot(thread).items.map((item) => item.text)).toEqual(["in doubt"]);
  expect(send).toHaveBeenCalledOnce();
});

it("keeps user reservations queued across a managed completion and a confirmed goal conflict", async () => {
  const send = vi.fn()
    .mockRejectedValueOnce(new JsonRpcError(GOAL_WORK_IN_PROGRESS, "목표 작업 검증 중"))
    .mockResolvedValueOnce("manual-turn");
  const queue = new NextTurnQueue(send, () => true);
  queue.enqueue(thread, "manual", "goal-1");
  queue.terminal(thread, "goal-1", "completed", true);
  expect(send).not.toHaveBeenCalled();
  expect(queue.snapshot(thread).items[0]?.state).toBe("queued");
  queue.resume(thread, null);
  await vi.waitFor(() => expect(queue.snapshot(thread).paused).toBe("목표 작업 검증 중"));
  expect(queue.snapshot(thread).items[0]?.state).toBe("queued");
  queue.terminal(thread, "goal-1", "completed", true);
  expect(send).toHaveBeenCalledOnce();
  queue.resume(thread, null);
  await vi.waitFor(() => expect(queue.snapshot(thread).waitingTurnId).toBe("manual-turn"));
  expect(send).toHaveBeenCalledTimes(2);
});

it("keeps a refused reservation with the reason, and does not know the result of a server error", async () => {
  const send = vi.fn()
    .mockRejectedValueOnce(new JsonRpcError(-32602, "이 대화는 다른 Claude Code 에 열려 있습니다."))
    .mockRejectedValueOnce(new JsonRpcError(-32603, "internal"));
  const queue = new NextTurnQueue(send, () => true);
  queue.enqueue(thread, "later", null);
  await vi.waitFor(() => expect(queue.snapshot(thread).paused).toBe("이 대화는 다른 Claude Code 에 열려 있습니다."));
  expect(queue.snapshot(thread).items[0]?.state).toBe("queued");
  expect(send).toHaveBeenCalledOnce();
  queue.resume(thread, null);
  await vi.waitFor(() => expect(queue.snapshot(thread).items[0]?.state).toBe("unknown"));
});

it("sends the images of a reservation with its text, and needs text only without images", async () => {
  const send = vi.fn(async () => "next");
  const queue = new NextTurnQueue(send, () => true);
  queue.enqueue(thread, "화면을 봐", completed, undefined, ["data:a"]);
  const { id } = queue.snapshot(thread).items[0]!;
  queue.edit(thread, id, " ");
  expect(() => queue.enqueue(thread, " ", completed)).toThrow("1~32,000자");
  queue.terminal(thread, completed, "completed");
  await vi.waitFor(() => expect(send).toHaveBeenCalledWith(thread, "", undefined, ["data:a"]));
});

it("counts only local rows across threads, including paused reservations, until removed", () => {
  const queue = new NextTurnQueue(vi.fn(), () => false);
  queue.started(thread, "goal-1");
  expect(queue.reservationCount()).toBe(0);
  queue.enqueue(thread, "local", "goal-1");
  queue.enqueue("elsewhere", "another", null);
  queue.pauseAll("disconnected");
  expect(queue.reservationCount()).toBe(2);
  queue.remove(thread, queue.snapshot(thread).items[0]!.id);
  expect(queue.reservationCount()).toBe(1);
  queue.dispose();
  expect(queue.reservationCount()).toBe(0);
});

describe("attachment reservations", () => {
  it("does not submit an item canceled during its async preflight", async () => {
    const send = vi.fn(async () => "next");
    let resolve!: (item: PreparedAttachment) => void;
    const pending = new Promise<PreparedAttachment>(done => { resolve = done; });
    const queue = new NextTurnQueue(send, () => true);
    queue.enqueue(thread, "draft", completed, { scope: "scope", prepare: () => pending });
    queue.terminal(thread, completed, "completed");
    queue.remove(thread, queue.snapshot(thread).items[0]!.id);
    resolve(preparation());
    await pending;
    expect(send).not.toHaveBeenCalled();
    expect(queue.snapshot(thread).items).toHaveLength(0);
  });

  it("only retries on an explicit user action and never resumes an ambiguous request", async () => {
    const prepared = preparation();
    const send = vi.fn(async (_thread, _text, beforeSend) => {
      beforeSend(11);
      if (send.mock.calls.length === 1) throw new JsonRpcError(-32602, "explicit rejection");
      throw new Error("connection lost");
    });
    const queue = new NextTurnQueue(send, () => true);
    const attachment = { scope: "scope", prepare: async () => prepared };
    queue.enqueue(thread, "draft", completed, attachment);
    queue.terminal(thread, completed, "completed");
    await vi.waitFor(() => expect(queue.snapshot(thread).attachmentNotice?.message).toContain("explicit rejection"));
    expect(prepared.failed).toHaveBeenCalledExactlyOnceWith(expect.any(JsonRpcError));
    expect(send).toHaveBeenCalledOnce();
    queue.enqueue(thread, "draft", null, attachment);
    await vi.waitFor(() => expect(queue.snapshot(thread).items[0]?.state).toBe("unknown"));
    expect(queue.reservationCount()).toBe(0);
    expect(() => queue.resume(thread, null)).toThrow("결과 불명");
    expect(send).toHaveBeenCalledTimes(2);
    expect(prepared.failed).toHaveBeenCalledTimes(2);
    expect(prepared.accepted).not.toHaveBeenCalled();
  });
});
