// 실측 녹화로 만든 픽스처를 대화 상태 모델에 그대로 흘려 넣어 시험한다.
import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

import { FrameBatcher } from "../src/renderer/conversation/frameBatcher";
import { appendNewerTurns, applyNotifications, isTurnInProgress, prependOlderTurns, transcriptFromThread, turnsWithOtherWriter, turnsWithTerminal, type TurnView } from "../src/renderer/conversation/transcript";
import type { TerminalState } from "../src/renderer/session/claudeTerminals";
import type { Turn } from "../src/shared/protocol/generated/v2/Turn";
import type { ThreadResumeResponse } from "../src/shared/protocol/generated/v2/ThreadResumeResponse";
import { APPROVAL_TURN_RECORDING, INTERRUPTED_TURN_RECORDING } from "./fake-gateway/fakeGateway";

interface Envelope {
  id?: number | string;
  method?: string;
  params?: unknown;
  result?: unknown;
}

/** 녹화에서 thread/resume 응답과 그 뒤 gateway 알림을 꺼낸다. */
function loadConversation(path: string) {
  const lines = readFileSync(path, "utf8")
    .split(/\r?\n/)
    .filter((line) => line.trim().length > 0)
    .map((line) => JSON.parse(line) as { direction: string; text: string })
    .map((record) => ({ direction: record.direction, message: JSON.parse(record.text) as Envelope }));
  const resumeRequest = lines.find((line) => line.direction === "client" && line.message.method === "thread/resume");
  const resumeIndex = lines.findIndex(
    (line) => line.direction === "gateway" && !line.message.method && line.message.id === resumeRequest?.message.id,
  );
  const resume = lines[resumeIndex]!.message.result as ThreadResumeResponse;
  const notifications = lines
    .slice(resumeIndex + 1)
    .filter((line) => line.direction === "gateway" && line.message.method && line.message.id === undefined)
    .map((line) => ({ method: line.message.method!, params: line.message.params }));
  return { resume, notifications };
}

it("draws a turn that another app runs as running, and keeps a turn that a person stopped", () => {
  const turn = (status: string, durationMs: number | null) => ({ id: "t", status, durationMs, items: [] }) as unknown as TurnView;
  const shown = (status: string, durationMs: number | null, elsewhere = true) => turnsWithOtherWriter([turn("completed", 1), turn(status, durationMs)], elsewhere).map((each) => each.status);
  expect(shown("interrupted", null)).toEqual(["completed", "inProgress"]);
  expect(shown("interrupted", 5_000)).toEqual(["completed", "interrupted"]);
  expect(shown("interrupted", null, false)).toEqual(["completed", "interrupted"]);
  expect(shown("completed", null)).toEqual(["completed", "completed"]);
});

describe("transcript from recorded conversations", () => {
  it("streams the approval turn: command output, agent text and completion", () => {
    const { resume, notifications } = loadConversation(APPROVAL_TURN_RECORDING);
    const initial = transcriptFromThread(resume.thread);
    expect(isTurnInProgress(initial)).toBe(true);

    const isAgentCompleted = (notification: { method: string; params: unknown }) =>
      notification.method === "item/completed" &&
      (notification.params as { item: { type: string } }).item.type === "agentMessage";
    const agentCompletedAt = notifications.findIndex(isAgentCompleted);
    const streamed = notifications.slice(0, agentCompletedAt);
    const deltas = streamed
      .filter((notification) => notification.method === "item/agentMessage/delta")
      .map((notification) => (notification.params as { delta: string }).delta)
      .join("");
    const agentText = (transcript: ReturnType<typeof transcriptFromThread>) => {
      const item = transcript.turns.at(-1)?.items.find((candidate) => candidate.type === "agentMessage");
      return item?.type === "agentMessage" ? item.text : null;
    };
    // While streaming, the agent text is the concatenation of the deltas so far.
    expect(agentText(applyNotifications(initial, streamed))).toBe(deltas);

    const final = applyNotifications(initial, notifications);
    const lastTurn = final.turns.at(-1)!;
    expect(lastTurn.status).toBe("completed");
    const command = lastTurn.items.find((item) => item.type === "commandExecution");
    expect(command).toMatchObject({ type: "commandExecution", status: "failed", exitCode: 1 });
    // item/completed carries the authoritative final text (the sanitized fixture rewrote deltas and final text separately).
    const completedText = (notifications[agentCompletedAt]!.params as { item: { text: string } }).item.text;
    expect(agentText(final)).toBe(completedText);
    expect(isTurnInProgress(final)).toBe(false);
  });

  it("marks the interrupted turn", () => {
    const { resume, notifications } = loadConversation(INTERRUPTED_TURN_RECORDING);
    const final = applyNotifications(transcriptFromThread(resume.thread), notifications);
    expect(final.turns.at(-1)?.status).toBe("interrupted");
  });

  it("ignores notifications for other threads and unknown methods", () => {
    const { resume } = loadConversation(APPROVAL_TURN_RECORDING);
    const initial = transcriptFromThread(resume.thread);
    const unchanged = applyNotifications(initial, [
      { method: "turn/completed", params: { threadId: "other", turn: { id: "x" } } },
      { method: "item/unknownKind/delta", params: { threadId: initial.threadId } },
    ]);
    expect(unchanged).toEqual(initial);
  });

  it("takes the new title from thread/name/updated and keeps it when the name is missing", () => {
    const { resume } = loadConversation(APPROVAL_TURN_RECORDING);
    const initial = transcriptFromThread(resume.thread);
    const renamed = applyNotifications(initial, [
      { method: "thread/name/updated", params: { threadId: initial.threadId, threadName: "Renamed" } },
      { method: "thread/name/updated", params: { threadId: initial.threadId } },
      { method: "thread/name/updated", params: { threadId: "other", threadName: "Other" } },
    ]);
    expect(renamed).toEqual({ ...initial, title: "Renamed" });
  });
});

describe("FrameBatcher", () => {
  it("applies everything pushed in one frame as a single ordered batch", () => {
    const frames: Array<() => void> = [];
    const batches: number[][] = [];
    const batcher = new FrameBatcher<number>((batch) => batches.push(batch), (callback) => frames.push(callback));
    batcher.push(1);
    batcher.push(2);
    batcher.push(3);
    expect(frames).toHaveLength(1);
    frames.shift()!();
    batcher.push(4);
    frames.shift()!();
    expect(batches).toEqual([[1, 2, 3], [4]]);
  });
});

describe("transcript keeps one entry per stored id (#2378)", () => {
  it("does not duplicate turns or items when the same notifications arrive again", () => {
    const { resume, notifications } = loadConversation(APPROVAL_TURN_RECORDING);
    const once = applyNotifications(transcriptFromThread(resume.thread), notifications);
    // 다시 붙은 뒤 같은 알림이 한 번 더 온다.
    const twice = applyNotifications(once, notifications);
    const ids = (transcript: typeof once) => transcript.turns.map((turn) => [turn.id, turn.items.map((item) => item.id)]);
    expect(ids(twice)).toEqual(ids(once));
    const itemIds = twice.turns.flatMap((turn) => turn.items.map((item) => item.id));
    expect(new Set(itemIds).size).toBe(itemIds.length);
  });

  it("does not duplicate a turn that an older page repeats", () => {
    const { resume } = loadConversation(INTERRUPTED_TURN_RECORDING);
    const initial = transcriptFromThread(resume.thread);
    const again = prependOlderTurns(initial, [...resume.thread.turns].reverse(), null);
    expect(again.turns.map((turn) => turn.id)).toEqual(initial.turns.map((turn) => turn.id));
  });
});

describe("a conversation that goes on in a terminal", () => {
  const turn = (id: string, ...items: object[]) => ({ id, status: "completed", error: null, items }) as unknown as Turn;
  const said = (text: string, phase: string | null = null) => ({ type: "agentMessage", id: text, text, phase });
  const conversation = (...turns: Turn[]) => transcriptFromThread({ ...loadConversation(APPROVAL_TURN_RECORDING).resume.thread, turns });

  it("puts the new page behind the turns that are read already", () => {
    const before = conversation(turn("a", said("1")), turn("b", said("2")));
    const read = (...page: Turn[]) => appendNewerTurns(before, page)?.turns.map(({ id, items }) => [id, items.length]);
    expect(read(turn("b", said("2"), said("3")), turn("a", said("1")))).toEqual([["a", 1], ["b", 2]]);
    expect(read(turn("c", said("4")), turn("b", said("2"), said("3")))).toEqual([["a", 1], ["b", 2], ["c", 1]]);
    // 되감았거나 새 턴이 많으면 이을 자리를 모른다.
    expect(read(turn("d"), turn("c"))).toBeUndefined();
    expect(read(turn("c"), turn("a"))).toBeUndefined();
    expect(appendNewerTurns(conversation(), [turn("a")])).toBeNull();
  });

  it("draws the last turn as running until its answer is there", () => {
    const status = (terminal: TerminalState | undefined, ...items: object[]) => turnsWithTerminal(conversation(turn("a"), turn("b", ...items)).turns, terminal).map((entry) => entry.status);
    expect(status("running", said("1", "commentary"))).toEqual(["completed", "inProgress"]);
    expect(status("approval", said("1"))).toEqual(["completed", "inProgress"]);
    for (const terminal of ["open", undefined] as const) expect(status(terminal, said("1"))).toEqual(["completed", "completed"]);
    expect(status("running", said("1", "final_answer"))).toEqual(["completed", "completed"]);
    expect(status("running", said("1", "final_answer"), { type: "akraRecap", id: "r" })).toEqual(["completed", "completed"]);
    expect(turnsWithTerminal([], "running")).toEqual([]);
  });
});
