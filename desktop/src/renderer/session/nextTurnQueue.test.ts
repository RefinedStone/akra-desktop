import { describe, expect, it, vi } from "vitest";
import { JsonRpcError } from "../rpc/jsonRpcClient";
import { NextTurnQueue, type PreparedAttachment } from "./nextTurnQueue";

const thread = "thread";
const completed = "previous";
const preparation = () => ({
  wire: "frozen", beforeSend: vi.fn(), accepted: vi.fn(), rejected: vi.fn(),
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
    expect(prepared.rejected).toHaveBeenCalledOnce();
    expect(send).toHaveBeenCalledOnce();
    queue.enqueue(thread, "draft", null, attachment);
    await vi.waitFor(() => expect(queue.snapshot(thread).items[0]?.state).toBe("unknown"));
    expect(() => queue.resume(thread, null)).toThrow("결과 불명");
    expect(send).toHaveBeenCalledTimes(2);
    expect(prepared.accepted).not.toHaveBeenCalled();
  });
});
