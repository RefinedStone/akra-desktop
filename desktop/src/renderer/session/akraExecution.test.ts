import { describe, expect, it } from "vitest";
import { akraExecution, executionGroups, executionText, isRemoteExecution, toolHostList, type AkraExecution } from "./akraExecution";

describe("akraExecution", () => {
  it("reads the shim's execution and names where tools run", () => {
    const remote = akraExecution({ akraExecution: { recorded: true, toolHost: { id: "mac", label: "Mac", location: "remote" }, workspace: null } });
    expect(isRemoteExecution(remote)).toBe(true);
    expect(executionText(remote!)).toBe("실행 위치: Mac (원격)");
    const none = akraExecution({ akraExecution: { recorded: true, toolHost: null, workspace: "/repo" } });
    expect(none).toEqual({ recorded: true, toolHost: null, workspace: "/repo" });
    expect(executionText(none!)).toBe("도구 없음");
    expect(executionText(akraExecution({ akraExecution: { recorded: false, toolHost: null, workspace: "/" } })!)).toContain("새 대화");
  });

  it("ignores a missing or wrong shape", () => {
    expect(akraExecution({ id: "codex-thread" })).toBeUndefined();
    expect(akraExecution({ akraExecution: { recorded: true, toolHost: { id: "x", label: "X", location: "moon" } } })).toBeUndefined();
  });

  it("keeps only valid tool hosts and a default that is listed", () => {
    expect(toolHostList({ data: [{ id: "win", label: "Windows", location: "local" }, { id: 1 }], defaultToolHost: "mac" }))
      .toEqual({ hosts: [{ id: "win", label: "Windows", location: "local" }], defaultToolHost: null });
  });

  it("groups remote threads by tool host id and keeps the others ungrouped in front", () => {
    const at = (id: string, label: string, location: "local" | "remote"): AkraExecution => ({ recorded: true, toolHost: { id, label, location }, workspace: null });
    const threads = [
      { id: "1", execution: at("mac", "Mac", "remote") },
      { id: "2", execution: { recorded: true, toolHost: null, workspace: "/" } },
      { id: "3", execution: at("win", "Windows", "local") },
      { id: "4", execution: at("mac2", "Mac", "remote") },
      { id: "5", execution: { recorded: false, toolHost: null, workspace: "/" } },
      { id: "6", execution: at("mac", "Mac", "remote") },
      { id: "7" },
    ];
    const groups = executionGroups(threads);
    expect(groups.ungrouped.map((thread) => thread.id)).toEqual(["2", "3", "5", "7"]);
    expect(groups.remote.map((group) => [group.title, group.threads.map((thread) => thread.id)])).toEqual([
      ["원격 · Mac (mac)", ["1", "6"]],
      ["원격 · Mac (mac2)", ["4"]],
    ]);
    expect(executionGroups(threads.slice(0, 1)).remote[0]?.title).toBe("원격 · Mac");
  });
});
