import { describe, expect, it, vi } from "vitest";
import { agentAnswerMessage } from "../../shared/agentAnswer";
import { submitAgentAnswer } from "./agentAnswerSubmission";

const text = agentAnswerMessage({ kind: "ask", id: "answer-1", values: { choice: "a" } });
const bridge = (token: string | null = "token") => ({
  claimReply: vi.fn(async () => token),
  finishReply: vi.fn(async () => undefined),
});

describe("agent answer submission", () => {
  it("claims only the identity and sends once with the existing dispatch boundary", async () => {
    const ipc = bridge();
    const send = vi.fn(async (beforeSend: (id: number) => void) => { beforeSend(1); return "turn"; });
    await submitAgentAnswer(ipc, "thread", text, () => true, send);
    expect(ipc.claimReply).toHaveBeenCalledWith("thread", { kind: "ask", id: "answer-1" });
    expect(send).toHaveBeenCalledTimes(1);
    expect(ipc.finishReply).toHaveBeenCalledWith("token", true);
  });

  it("does not send when another window owns the answer", async () => {
    const ipc = bridge(null);
    const send = vi.fn(async () => "turn");
    await expect(submitAgentAnswer(ipc, "thread", text, () => true, send)).rejects.toThrow();
    expect(send).not.toHaveBeenCalled();
    expect(ipc.finishReply).not.toHaveBeenCalled();
  });

  it("releases only before dispatch; a lost acknowledgement keeps the claim closed", async () => {
    const ipc = bridge();
    await expect(submitAgentAnswer(ipc, "thread", text, () => true, async () => { throw new Error("not connected"); })).rejects.toThrow();
    expect(ipc.finishReply).toHaveBeenLastCalledWith("token", false);
    await expect(submitAgentAnswer(ipc, "thread", text, () => true, async (beforeSend) => { beforeSend(1); return undefined; })).rejects.toThrow();
    expect(ipc.finishReply).toHaveBeenLastCalledWith("token", true);
  });

  it("rechecks the displayed conversation after the asynchronous claim", async () => {
    const ipc = bridge();
    const current = vi.fn().mockReturnValueOnce(true).mockReturnValueOnce(false);
    const send = vi.fn(async () => "turn");
    await expect(submitAgentAnswer(ipc, "thread", text, current, send)).rejects.toThrow();
    expect(send).not.toHaveBeenCalled();
    expect(ipc.finishReply).toHaveBeenCalledWith("token", false);
  });
});
