import { describe, expect, it } from "vitest";
import { akraExecution, executionText, isRemoteExecution, toolHostList } from "./akraExecution";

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
});
