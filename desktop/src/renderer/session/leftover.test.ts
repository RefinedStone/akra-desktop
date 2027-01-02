import { describe, expect, it } from "vitest";

import { JsonRpcError } from "../rpc/jsonRpcClient";
import { readLeftover } from "./leftover";

const text = (value: string) => ({ type: "text", text: value, text_elements: [] });
const ask = (answers: Record<string, unknown>) => async <T>(method: string): Promise<T> => {
  const answer = answers[method];
  if (answer instanceof Error) throw answer;
  return answer as T;
};
const empty = { "thread/queue/list": { data: [] }, "thread/goal/get": { goal: null } };

describe("readLeftover", () => {
  it("names queued messages and only a goal that starts by itself", async () => {
    const queue = { data: [{ id: "q1", input: [text("하나"), { type: "localImage", path: "a.png" }, text("둘")] }, { id: "q2", input: [{ type: "localImage", path: "a.png" }] }] };
    expect(await readLeftover(ask({ ...empty, "thread/queue/list": queue }), "t")).toEqual({ queued: [{ id: "q1", text: "하나\n둘" }, { id: "q2", text: "" }], goal: null });
    expect(await readLeftover(ask({ ...empty, "thread/goal/get": { goal: { objective: "끝내기", status: "active" } } }), "t")).toEqual({ queued: [], goal: "끝내기" });
    for (const status of ["paused", "blocked", "complete", "usageLimited"]) {
      expect(await readLeftover(ask({ ...empty, "thread/goal/get": { goal: { objective: "끝내기", status } } }), "t")).toBeNull();
    }
  });

  it("treats a request that this Codex does not know as nothing left, but not a lost answer", async () => {
    const unknown = new JsonRpcError(-32601, "unknown method");
    expect(await readLeftover(ask({ "thread/queue/list": unknown, "thread/goal/get": unknown }), "t")).toBeNull();
    await expect(readLeftover(ask({ ...empty, "thread/queue/list": new Error("closed") }), "t")).rejects.toThrow("closed");
    await expect(readLeftover(ask({ ...empty, "thread/goal/get": new JsonRpcError(-32603, "database is locked") }), "t")).rejects.toThrow("locked");
  });
});
