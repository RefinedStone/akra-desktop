import { createHash } from "node:crypto";
import { mkdir, mkdtemp, realpath, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, test, vi } from "vitest";

import { installFixtureCore } from "./fixtures/installedTunnelCore";
import { delegatedTunnelStatus, tunnelClientStateRoot, tunnelConnectionEvidence } from "../src/main/delegatedTunnelStatus";

test("delegated status reads existing and current manifests and rejects unknown schemas", async () => {
  const home = await mkdtemp(join(tmpdir(), "akra-tunnel-manifest-"));
  try {
    const runtime = join(home, "runtime", "cokacremote");
    const dist = join(runtime, "dist", "src");
    const entry = "fixture";
    const entrySha256 = createHash("sha256").update(entry).digest("hex");
    await mkdir(dist, { recursive: true });
    await writeFile(join(dist, "stdio-server.js"), entry);
    for (const [schemaVersion, install] of [[22, "ready"], [23, "ready"], [24, "invalid"], [999, "invalid"]] as const) {
      await writeFile(join(runtime, ".akra-runtime.json"), JSON.stringify({ schemaVersion, entrySha256 }));
      expect(await delegatedTunnelStatus(home)).toEqual({ install, connection: "unknown" });
    }
    const coreContractSha256 = await installFixtureCore(runtime);
    await writeFile(join(runtime, ".akra-runtime.json"), JSON.stringify({ schemaVersion: 24, entrySha256, coreContractSha256 }));
    expect((await delegatedTunnelStatus(home)).install).toBe("ready");
    await writeFile(join(runtime, "node_modules", "akra-tunnel-core", "activity.mjs"), "// different build");
    expect((await delegatedTunnelStatus(home)).install).toBe("invalid");
  } finally {
    await rm(home, { recursive: true, force: true });
  }
});

test("tunnel connection requires current control-plane evidence", async () => {
  const home = await mkdtemp(join(tmpdir(), "akra-tunnel-status-"));
  try {
    await writeFile(join(home, "config.json"), JSON.stringify({ alias: "fixture" }));
    const healthFile = join(home, "tunnel", "health.url");
    const status = { process_running: true, healthy: true, ready: true, process: { pid: 42, health_url_file: healthFile } };
    const run = vi.fn()
      .mockResolvedValueOnce({ process_running: false })
      .mockResolvedValueOnce(status).mockResolvedValueOnce({})
      .mockResolvedValueOnce(status).mockResolvedValueOnce({ control_plane_poll: { ok: true, value: Date.now() / 1_000 - 120 } })
      .mockResolvedValueOnce(status).mockResolvedValueOnce({ control_plane_poll: { ok: true, value: Date.now() / 1_000 - 1 } });
    for (const result of ["offline", "unknown", "offline", "connected"]) {
      expect((await tunnelConnectionEvidence(home, run)).connection).toBe(result);
    }
    expect(run.mock.calls.map(([, args]) => args[0])).toEqual(["runtimes", "runtimes", "health", "runtimes", "health", "runtimes", "health"]);
    const state = join(await realpath(home), "client-state");
    expect(run.mock.calls.every(([, , directory]) => directory === state)).toBe(true);
    expect(run).toHaveBeenLastCalledWith(expect.any(String), [
      "health", "--url-file", healthFile, "--require-control-plane-poll", "--pid", "42", "--json",
    ], state);
  } finally {
    await rm(home, { recursive: true, force: true });
  }
});

test("tunnel connection accepts health files only under the home or the tunnel-client state root", async () => {
  const home = await mkdtemp(join(tmpdir(), "akra-tunnel-status-"));
  const stateRoot = await mkdtemp(join(tmpdir(), "tunnel-client-state-"));
  try {
    await writeFile(join(home, "config.json"), JSON.stringify({ alias: "fixture" }));
    const fresh = { control_plane_poll: { ok: true, value: Date.now() / 1_000 - 1 } };
    const statusFor = (file: string) => ({ process_running: true, healthy: true, ready: true, health_url_file: file, process: { pid: 42 } });
    const run = vi.fn()
      .mockResolvedValueOnce(statusFor(join(stateRoot, "health", "fixture.url"))).mockResolvedValueOnce(fresh)
      .mockResolvedValueOnce(statusFor(join(stateRoot, "..", "elsewhere.url")));
    expect((await tunnelConnectionEvidence(home, run, stateRoot)).connection).toBe("connected");
    expect((await tunnelConnectionEvidence(home, run, stateRoot)).connection).toBe("unknown");
    expect(run).toHaveBeenCalledTimes(3);
  } finally {
    await rm(home, { recursive: true, force: true });
    await rm(stateRoot, { recursive: true, force: true });
  }
});

test("tunnel-client state root follows XDG_STATE_HOME", () => {
  expect(tunnelClientStateRoot({ XDG_STATE_HOME: "/state" }, "/home/user")).toBe(join("/state", "tunnel-client"));
  expect(tunnelClientStateRoot({}, "/home/user")).toBe(join("/home/user", ".local", "state", "tunnel-client"));
});

test("tunnel connection evidence names the reason or the poll age", async () => {
  const home = await mkdtemp(join(tmpdir(), "akra-tunnel-evidence-"));
  try {
    const never = vi.fn();
    expect(await tunnelConnectionEvidence(home, never)).toEqual({ connection: "unknown", reason: "config_missing" });
    await writeFile(join(home, "config.json"), JSON.stringify({ alias: "../bad" }));
    expect(await tunnelConnectionEvidence(home, never)).toEqual({ connection: "unknown", reason: "config_invalid" });
    expect(never).not.toHaveBeenCalled();
    await writeFile(join(home, "config.json"), JSON.stringify({ alias: "fixture" }));
    const status = { process_running: true, healthy: true, ready: true, process: { pid: 42, health_url_file: join(home, "health.url") } };
    const poll = (seconds: number) => ({ control_plane_poll: { ok: true, value: Date.now() / 1_000 - seconds } });
    const stale = poll(120);
    const fresh = poll(5);
    const run = vi.fn()
      .mockResolvedValueOnce({ process_running: true, healthy: true, ready: false })
      .mockResolvedValueOnce(status).mockResolvedValueOnce(stale)
      .mockResolvedValueOnce(status).mockResolvedValueOnce(fresh)
      .mockResolvedValueOnce({ ...status, process: {} })
      .mockRejectedValueOnce(new Error("spawn failed"));
    expect(await tunnelConnectionEvidence(home, run)).toEqual({ connection: "offline", reason: "runtime_unready" });
    expect(await tunnelConnectionEvidence(home, run)).toEqual({
      connection: "offline", reason: "stale", lastControlPollAt: Math.round(stale.control_plane_poll.value * 1000),
    });
    expect(await tunnelConnectionEvidence(home, run)).toEqual({
      connection: "connected", pollAgeSeconds: 5, lastControlPollAt: Math.round(fresh.control_plane_poll.value * 1000),
    });
    expect(await tunnelConnectionEvidence(home, run)).toEqual({ connection: "unknown", reason: "failed" });
    expect(await tunnelConnectionEvidence(home, run)).toEqual({ connection: "unknown", reason: "failed" });
  } finally {
    await rm(home, { recursive: true, force: true });
  }
});

test("runtime status separates missing runtime, corrupt configuration and transport failure", async () => {
  const home = await mkdtemp(join(tmpdir(), "akra-tunnel-errors-"));
  try {
    const run = vi.fn();
    await mkdir(join(home, "config.json"));
    expect(await tunnelConnectionEvidence(home, run)).toEqual({ connection: "unknown", reason: "failed" });
    await rm(join(home, "config.json"), { recursive: true });
    await writeFile(join(home, "config.json"), "{");
    expect(await tunnelConnectionEvidence(home, run)).toEqual({ connection: "unknown", reason: "config_invalid" });
    expect(run).not.toHaveBeenCalled();
    await writeFile(join(home, "config.json"), JSON.stringify({ alias: "fixture" }));
    run.mockRejectedValueOnce(Object.assign(new Error("exit"), { code: 1, stderr: "unknown alias fixture" }))
      .mockRejectedValueOnce(Object.assign(new Error("timeout"), { code: 1, killed: true, stderr: "runtime not found" }))
      .mockRejectedValueOnce(Object.assign(new Error("spawn"), { code: "ENOENT", stderr: "not found" }))
      .mockResolvedValueOnce({ process_running: false })
      .mockResolvedValueOnce({ process_running: true, healthy: false });
    expect(await tunnelConnectionEvidence(home, run)).toEqual({ connection: "offline", reason: "runtime_stopped" });
    expect(await tunnelConnectionEvidence(home, run)).toEqual({ connection: "unknown", reason: "failed" });
    expect(await tunnelConnectionEvidence(home, run)).toEqual({ connection: "unknown", reason: "failed" });
    expect(await tunnelConnectionEvidence(home, run)).toEqual({ connection: "offline", reason: "runtime_stopped" });
    expect(await tunnelConnectionEvidence(home, run)).toEqual({ connection: "offline", reason: "runtime_unready" });
  } finally {
    await rm(home, { recursive: true, force: true });
  }
});
