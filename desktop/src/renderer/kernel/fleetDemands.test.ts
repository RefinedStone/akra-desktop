import { describe, expect, it } from "vitest";

import type { AttentionItem } from "../../shared/kernel-protocol/generated";
import type { PendingApproval } from "../conversation/approvals";
import type { WorkspaceFolder } from "../session/desktopStore";
import type { Goal } from "../session/goalControl";
import type { ThreadMarkSource } from "../sidebar/threadStatus";
import { fleetDemands, fleetFollows } from "./fleetDemands";

const thread = (id: string, failed = false) => ({ id, title: id, updatedAt: 1, branch: null, failed }) as unknown as WorkspaceFolder["threads"][number];
const folders = [{ cwd: "/work/a", threads: [thread("t1"), thread("t2", true), thread("t3")] }, { cwd: "/work/b", threads: [thread("t4")] }] as WorkspaceFolder[];
const approval = (threadId: string, kind: PendingApproval["kind"] = "command") => ({ requestId: `r-${threadId}`, kind, threadId, turnId: "turn", itemId: "item", command: "npm test", cwd: null, reason: null }) as PendingApproval;
const item = (cause: AttentionItem["cause"], kind: AttentionItem["subject"]["kind"], id: string): AttentionItem => ({ id: `${kind}:${id}:1`, revision: "1", cause, subject: { kind, id }, summary: id, next: [] });
const marks = (value: Partial<ThreadMarkSource> = {}): ThreadMarkSource => ({ activeThreadIds: [], unreadThreadIds: [], pendingApprovals: [], ...value });
const list = (value: Partial<Parameters<typeof fleetDemands>[0]>) =>
  fleetDemands({ folders, marks: marks(), goals: [], repositories: [], ...value }).map((each) => `${each.group} ${each.kind} ${each.kind === "item" ? each.item.subject.id : each.kind === "goal" ? each.goal.id : each.thread.id}`);

describe("fleetDemands", () => {
  it("같은 대화의 커널 승인 항목은 명령이 있는 승인 줄로 합친다", () => {
    const repositories = [{ workspace: "/work/a", kernel: "k", items: [item("approval_pending", "thread", "t1"), item("turn_failed", "thread", "t1")] }];
    expect(list({ marks: marks({ pendingApprovals: [approval("t1")] }), repositories })).toEqual(["stopped approval t1", "check item t1", "check failure t2"]);
    expect(list({ repositories })).toEqual(["stopped item t1", "check item t1", "check failure t2"]);
  });

  it("폴더 둘이 커널 하나를 함께 쓰면 한 번만 센다", () => {
    const items = [item("task_proposed", "task", "x")];
    expect(list({ folders: [], repositories: [{ workspace: "/work/a", kernel: "k", items }, { workspace: "/work/a-worktree", kernel: "k", items }] })).toEqual(["offer item x"]);
  });

  it("커널이 알린 실패는 대화의 실패로 다시 세지 않는다", () => {
    expect(list({ repositories: [{ workspace: "/work/a", kernel: "k", items: [item("turn_failed", "thread", "t2")] }] })).toEqual(["check item t2"]);
  });

  it("단추로 답할 수 없는 요청과 모델의 물음은 대화를 여는 줄이다", () => {
    expect(list({ marks: marks({ pendingApprovals: [approval("t1", "userInput")], askThreadIds: ["t4"] }) })).toEqual(["stopped question t1", "check failure t2", "stopped question t4"]);
  });

  it("터미널의 Claude 가 기다리면 할 일이고, 이 창의 물음이 먼저이다", () => {
    const terminals = { t1: "approval", t3: "question", t4: "running" } as const;
    const waiting = (value: Partial<ThreadMarkSource>) => fleetDemands({ folders, marks: marks({ terminals, ...value }), goals: [], repositories: [] })
      .flatMap((each) => each.kind === "question" ? [[each.thread.id, each.terminal]] : []);
    expect(waiting({})).toEqual([["t1", "approval"], ["t3", "question"]]);
    expect(waiting({ askThreadIds: ["t1"] })).toEqual([["t1", undefined], ["t3", "question"]]);
  });

  it("확인할 목표만 할 일이 된다", () => {
    const goal = (id: string, phase: Goal["phase"]) => ({ id, phase, revision: 1, events: [] }) as unknown as Goal;
    expect(list({ folders: [], goals: [goal("g1", "blocked"), goal("g2", "running")] })).toEqual(["stopped goal g1"]);
  });

  it("작업 중과 읽을 것은 상태로 고른다", () => {
    const source = marks({ activeThreadIds: ["t1"], unreadThreadIds: ["t4"] });
    expect(fleetFollows(folders, source, "running").map((each) => each.id)).toEqual(["t1"]);
    expect(fleetFollows(folders, source, "unread").map((each) => each.id)).toEqual(["t4"]);
  });
});
