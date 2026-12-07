import { describe, expect, it, vi } from "vitest";
import { reconcileRemoteSessions } from "../src/renderer/session/remoteSessions";

describe("remote session reconciliation", () => {
  it("preserves an unrelated host and its in-flight state across Dots and permission changes", () => {
    const sessions = new Map<string, { host: string; writable: boolean; pending: boolean }>();
    const create = vi.fn((host: string, writable: boolean) => ({ host, writable, pending: false }));
    const update = vi.fn((session: { writable: boolean }, writable: boolean) => { session.writable = writable; });
    const close = vi.fn((_host: string, _session: { writable: boolean }) => {});
    const reconcile = (hosts: string[], writes: string[]) => reconcileRemoteSessions(sessions, hosts, writes, create, update, close);
    reconcile(["a"], ["a"]);
    const a = sessions.get("a")!;
    a.pending = true;
    reconcile(["a", "cloud", "b"], ["a", "b"]);
    reconcile(["a", "cloud", "b"], ["a"]);
    reconcile(["a", "b"], ["a", "b"]);
    expect(sessions.get("a")).toBe(a);
    expect(a.pending).toBe(true);
    expect(a.writable).toBe(true);
    expect(close.mock.calls.map(call => call[0])).toEqual(["cloud"]);
    expect(create.mock.calls.filter(call => call[0] === "a")).toHaveLength(1);
    reconcile(["a", "b"], ["b"]);
    expect(sessions.get("a")).toBe(a);
    expect(a.writable).toBe(false);
    expect(a.pending).toBe(true);
  });
});
