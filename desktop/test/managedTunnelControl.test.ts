import { mkdir, mkdtemp, readFile, realpath, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { resolveTunnelHome } from "akra-tunnel-core/tunnel";
import { expect, test, vi } from "vitest";
import { ManagedTunnelControl, parseTunnelControlRequest } from "../src/main/managedTunnelControl";

test("only accepts the renderer operations and their typed settings", () => {
  expect(parseTunnelControlRequest({ operation: "recover" })).toBeNull();
  expect(parseTunnelControlRequest({ operation: "configure", tunnelId: "fixture", runtimeApiKey: [] })).toBeNull();
  expect(parseTunnelControlRequest({ operation: "start", id: 99 })).toEqual({ operation: "start" });
});

test.each(["before startup", "during bundle lookup"])("defers automatic recovery if the screen locked %s", async (lockTime) => {
  const root = await mkdtemp(join(tmpdir(), "akra-desktop-recovery-lock-"));
  const cli = join(root, "fixture.cjs");
  const trace = join(root, "operations");
  const preference = join(root, "intent");
  await writeFile(cli, `const {appendFileSync} = require('node:fs');
process.on('message', ({id, operation}) => {
  appendFileSync(${JSON.stringify(trace)}, operation + '\\n');
  process.send({id, ok: true});
});`);
  const bundle = { artifactHome: root, manager: root, node: process.execPath, cli, desktopControlVersion: 1 } as const;
  let locked = lockTime === "before startup";
  const installed = vi.fn(async () => bundle);
  const control = new ManagedTunnelControl(installed, () => root, preference, () => locked);

  try {
    expect(await control.control({ operation: "start" })).toEqual({ status: "ok" });
    if (lockTime === "during bundle lookup") {
      installed.mockImplementationOnce(async () => {
        locked = true;
        return bundle;
      });
    }
    // The application never received a lock-screen event for this observation.
    control.watch();
    expect(await control.control({ operation: "configuration" })).toEqual({ status: "ok" });
    expect(await readFile(trace, "utf8")).toBe("start\nconfiguration\n");

    locked = false;
    control.setPowerHold("locked", false);
    expect(await control.control({ operation: "configuration" })).toEqual({ status: "ok" });
    expect(await readFile(trace, "utf8")).toBe("start\nconfiguration\nrecover\nconfiguration\n");
  } finally {
    control.dispose();
    await rm(root, { recursive: true, force: true, maxRetries: 6 });
  }
});

test("serializes start and stop and resumes recovery after both power holds release", async () => {
  const root = await mkdtemp(join(tmpdir(), "akra-desktop-control-"));
  const cli = join(root, "fixture.cjs");
  const preference = join(root, "intent");
  const trace = join(root, "operations");
  const stateTrace = join(root, "client-state-directory");
  const home = join(root, "home");
  await mkdir(home);
  const state = join(await realpath(home), "client-state");
  await writeFile(cli, `const {appendFileSync} = require('node:fs');
process.on('message', ({id, operation}) => {
  appendFileSync(${JSON.stringify(trace)}, operation + '\\n');
  appendFileSync(${JSON.stringify(stateTrace)}, process.env.TUNNEL_CLIENT_STATE_DIR + '\\n');
  process.send({id, ok: true});
});`);
  const control = new ManagedTunnelControl(async () => ({
    artifactHome: join(root, "bundle"), manager: root, node: process.execPath, cli, desktopControlVersion: 1,
  }), () => home, preference);
  try {
    await writeFile(preference, home);
    control.watch();
    expect(await control.control({ operation: "configuration" })).toEqual({ status: "ok" });
    expect(await readFile(trace, "utf8")).toBe("configuration\n");
    await writeFile(trace, "");
    expect(await Promise.all([control.control({ operation: "start" }), control.control({ operation: "stop" })]))
      .toEqual([{ status: "ok" }, { status: "ok" }]);
    await expect(readFile(preference, "utf8")).rejects.toMatchObject({ code: "ENOENT" });
    expect(await control.control({ operation: "start" })).toEqual({ status: "ok" });
    expect(await readFile(preference, "utf8")).toBe(JSON.stringify([home, state]));
    control.setPowerHold("locked", true);
    control.setPowerHold("suspended", true);
    control.watch();
    control.setPowerHold("suspended", false);
    expect(await readFile(trace, "utf8")).toBe("start\nstop\nstart\n");
    control.setPowerHold("locked", false);
    await vi.waitFor(async () => expect(await readFile(trace, "utf8")).toBe("start\nstop\nstart\nrecover\n"));
    await control.control({ operation: "configuration" });

    const stop = control.control({ operation: "stop" });
    control.setPowerHold("locked", false);
    expect(await stop).toEqual({ status: "ok" });
    await control.control({ operation: "configuration" });
    expect(await readFile(trace, "utf8")).toBe("start\nstop\nstart\nrecover\nconfiguration\nstop\nconfiguration\n");
    expect((await readFile(stateTrace, "utf8")).trimEnd().split("\n")).toEqual(Array(8).fill(state));
  } finally {
    control.dispose();
    await rm(root, { recursive: true, force: true, maxRetries: 6 });
  }
});

test("disposing Desktop releases its control connection and preserves recovery intent", async () => {
  const root = await mkdtemp(join(tmpdir(), "akra-desktop-recovery-dispose-"));
  const cli = join(root, "fixture.cjs");
  const trace = join(root, "operations");
  const preference = join(root, "intent");
  await writeFile(cli, `const {appendFileSync} = require("node:fs");
process.on("message", ({id, operation}) => {
  appendFileSync(${JSON.stringify(trace)}, operation + "\\n");
  process.send({id, ok: true});
});
process.on("disconnect", () => appendFileSync(${JSON.stringify(trace)}, "disconnect\\n"));`);
  const bundle = { artifactHome: root, manager: root, node: process.execPath, cli, desktopControlVersion: 1 } as const;
  const control = new ManagedTunnelControl(async () => bundle, () => root, preference);
  const reopened = new ManagedTunnelControl(async () => bundle, () => root, preference);

  try {
    expect(await control.control({ operation: "start" })).toEqual({ status: "ok" });
    const binding = await readFile(preference, "utf8");

    control.setPowerHold("suspended", true);
    control.watch();
    control.dispose();
    control.setPowerHold("suspended", false);
    control.watch();
    expect(await control.control({ operation: "configuration" })).toEqual({ status: "unavailable" });
    await vi.waitFor(async () => expect(await readFile(trace, "utf8")).toBe("start\ndisconnect\n"));
    expect(await readFile(preference, "utf8")).toBe(binding);

    reopened.watch();
    await vi.waitFor(async () => expect(await readFile(trace, "utf8")).toBe("start\ndisconnect\nrecover\n"));
    reopened.dispose();
    await vi.waitFor(async () => expect(await readFile(trace, "utf8")).toBe("start\ndisconnect\nrecover\ndisconnect\n"));
  } finally {
    reopened.dispose();
    control.dispose();
    await rm(root, { recursive: true, force: true, maxRetries: 6 });
  }
});

test("a lost stop reply does not re-enable recovery after unlock or restart", async () => {
  const root = await mkdtemp(join(tmpdir(), "akra-desktop-stop-"));
  const cli = join(root, "fixture.cjs");
  const preference = join(root, "intent");
  const trace = join(root, "operations");
  await writeFile(cli, `const {appendFileSync} = require('node:fs');
process.on('message', ({id, operation}) => {
  appendFileSync(${JSON.stringify(trace)}, operation + '\\n');
  if (operation === 'stop') process.exit(0);
  process.send({id, ok: true});
});`);
  const createControl = () => new ManagedTunnelControl(async () => ({
    artifactHome: root, manager: root, node: process.execPath, cli, desktopControlVersion: 1,
  }), () => root, preference);
  const control = createControl();
  const restarted = createControl();

  try {
    expect(await control.control({ operation: "start" })).toEqual({ status: "ok" });
    control.setPowerHold("locked", true);
    expect(await control.control({ operation: "stop" })).toEqual({ status: "failed" });
    control.setPowerHold("locked", false);
    expect(await control.control({ operation: "configuration" })).toEqual({ status: "ok" });
    control.dispose();

    restarted.watch();
    expect(await restarted.control({ operation: "configuration" })).toEqual({ status: "ok" });
    expect(await readFile(trace, "utf8")).toBe("start\nstop\nconfiguration\nconfiguration\n");
    await expect(readFile(preference, "utf8")).rejects.toMatchObject({ code: "ENOENT" });

    expect(await restarted.control({ operation: "start" })).toEqual({ status: "ok" });
    restarted.setPowerHold("suspended", true);
    restarted.setPowerHold("suspended", false);
    expect(await restarted.control({ operation: "configuration" })).toEqual({ status: "ok" });
    expect(await readFile(trace, "utf8")).toBe("start\nstop\nconfiguration\nconfiguration\nstart\nrecover\nconfiguration\n");
  } finally {
    restarted.dispose();
    control.dispose();
    await rm(root, { recursive: true, force: true, maxRetries: 6 });
  }
});

test.each([
  { stopWhileRecovering: false, expected: "start\nrecover\nrecover\nconfiguration\n" },
  { stopWhileRecovering: true, expected: "start\nrecover\nstop\nconfiguration\n" },
])("retains a wake during recovery without undoing a queued stop ($stopWhileRecovering)", async ({ stopWhileRecovering, expected }) => {
  const root = await mkdtemp(join(tmpdir(), "akra-desktop-recovery-wake-"));
  const cli = join(root, "fixture.cjs");
  const preference = join(root, "intent");
  const trace = join(root, "operations");
  const reply = join(root, "release-first-recovery");
  await writeFile(cli, `const {appendFileSync, existsSync} = require('node:fs');
let firstRecovery = true;
process.on('message', ({id, operation}) => {
  appendFileSync(${JSON.stringify(trace)}, operation + '\\n');
  if (operation !== 'recover' || !firstRecovery) return process.send({id, ok: true});
  firstRecovery = false;
  const timer = setInterval(() => {
    if (!existsSync(${JSON.stringify(reply)})) return;
    clearInterval(timer);
    process.send({id, ok: true});
  }, 10);
  timer.unref();
});`);
  const control = new ManagedTunnelControl(async () => ({
    artifactHome: root, manager: root, node: process.execPath, cli, desktopControlVersion: 1,
  }), () => root, preference);

  try {
    expect(await control.control({ operation: "start" })).toEqual({ status: "ok" });
    control.watch();
    await vi.waitFor(async () => expect(await readFile(trace, "utf8")).toBe("start\nrecover\n"));

    control.setPowerHold("locked", true);
    control.setPowerHold("suspended", true);
    const stop = stopWhileRecovering ? control.control({ operation: "stop" }) : undefined;
    control.setPowerHold("suspended", false);
    control.setPowerHold("locked", false);
    await writeFile(reply, "");
    if (stop) expect(await stop).toEqual({ status: "ok" });

    if (!stopWhileRecovering) {
      await vi.waitFor(async () => expect(await readFile(trace, "utf8")).toBe("start\nrecover\nrecover\n"));
    }
    expect(await control.control({ operation: "configuration" })).toEqual({ status: "ok" });
    expect(await readFile(trace, "utf8")).toBe(expected);
  } finally {
    control.dispose();
    await rm(root, { recursive: true, force: true, maxRetries: 6 });
  }
});

test("a queued stop skips recovery that has not been sent to the worker", async () => {
  const root = await mkdtemp(join(tmpdir(), "akra-desktop-recovery-stop-priority-"));
  const cli = join(root, "fixture.cjs");
  const preference = join(root, "intent");
  const trace = join(root, "operations");
  await writeFile(cli, `const {appendFileSync} = require("node:fs");
process.on("message", ({id, operation}) => {
  appendFileSync(${JSON.stringify(trace)}, operation + "\\n");
  process.send({id, ok: true});
});`);
  const bundle = { artifactHome: root, manager: root, node: process.execPath, cli, desktopControlVersion: 1 } as const;
  const installed = vi.fn(async () => bundle);
  const control = new ManagedTunnelControl(installed, () => root, preference);
  let completeLookup: (() => void) | undefined;

  try {
    expect(await control.control({ operation: "start" })).toEqual({ status: "ok" });
    installed.mockImplementationOnce(async () => {
      await new Promise<void>(resolve => { completeLookup = resolve; });
      return bundle;
    });
    control.watch();
    await vi.waitFor(() => expect(completeLookup).toBeTypeOf("function"));

    const stopping = control.control({ operation: "stop" });
    completeLookup?.();
    expect(await stopping).toEqual({ status: "ok" });
    expect(await readFile(trace, "utf8")).toBe("start\nstop\n");
    await expect(readFile(preference, "utf8")).rejects.toMatchObject({ code: "ENOENT" });

    expect(await control.control({ operation: "start" })).toEqual({ status: "ok" });
    control.setPowerHold("suspended", true);
    control.setPowerHold("suspended", false);
    expect(await control.control({ operation: "configuration" })).toEqual({ status: "ok" });
    expect(await readFile(trace, "utf8")).toBe("start\nstop\nstart\nrecover\nconfiguration\n");
  } finally {
    completeLookup?.();
    control.dispose();
    await rm(root, { recursive: true, force: true, maxRetries: 6 });
  }
});

test("a queued stop stays with its requested profile and keeps another profile's recovery", async () => {
  const root = await mkdtemp(join(tmpdir(), "akra-desktop-stop-profile-"));
  const cli = join(root, "fixture.cjs");
  const preference = join(root, "intent");
  const trace = join(root, "operations");
  const first = join(root, "first");
  const second = join(root, "second");
  await Promise.all([mkdir(first), mkdir(second)]);
  await writeFile(cli, `const {appendFileSync} = require("node:fs");
process.on("message", ({id, operation}) => {
  appendFileSync(${JSON.stringify(trace)}, JSON.stringify([operation, process.env.AKRA_TUNNEL_HOME]) + "\\n");
  process.send({id, ok: true});
});`);
  const bundle = { artifactHome: root, manager: root, node: process.execPath, cli, desktopControlVersion: 1 } as const;
  const installed = vi.fn(async () => bundle);
  let home = second;
  let releaseLookup: (() => void) | undefined;
  const control = new ManagedTunnelControl(installed, () => home, preference);
  const operations = async () => (await readFile(trace, "utf8")).trimEnd().split("\n").map(line => JSON.parse(line) as [string, string]);

  try {
    expect(await control.control({ operation: "start" })).toEqual({ status: "ok" });
    const secondIntent = await readFile(preference, "utf8");
    home = first;
    installed.mockImplementationOnce(async () => {
      await new Promise<void>(resolve => { releaseLookup = resolve; });
      return bundle;
    });
    const reading = control.control({ operation: "configuration" });
    await vi.waitFor(() => expect(releaseLookup).toBeTypeOf("function"));

    const stopped = control.control({ operation: "stop" });
    home = second;
    releaseLookup?.();

    expect(await reading).toEqual({ status: "ok" });
    expect(await stopped).toEqual({ status: "ok" });
    expect(await operations()).toEqual([["start", second], ["configuration", first], ["stop", first]]);
    expect(await readFile(preference, "utf8")).toBe(secondIntent);

    control.watch();
    await vi.waitFor(async () => expect((await operations()).at(-1)).toEqual(["recover", second]));
  } finally {
    releaseLookup?.();
    control.dispose();
    await rm(root, { recursive: true, force: true, maxRetries: 6 });
  }
});

test("recovery stays bound to the profile that received the start request", async () => {
  const root = await mkdtemp(join(tmpdir(), "akra-desktop-recovery-profile-"));
  const cli = join(root, "fixture.cjs");
  const trace = join(root, "operations");
  const started = join(root, "reply-to-start");
  const preference = join(root, "intent");
  const originalHome = await realpath(root);
  const otherHome = join(originalHome, "other");
  let home = originalHome;
  await mkdir(otherHome);
  await writeFile(cli, `const {appendFileSync, existsSync} = require('node:fs');
process.on('message', ({id, operation}) => {
  appendFileSync(${JSON.stringify(trace)}, JSON.stringify([operation, process.env.AKRA_TUNNEL_HOME]) + '\\n');
  if (operation !== 'start') return process.send({id, ok: true});
  const timer = setInterval(() => {
    if (!existsSync(${JSON.stringify(started)})) return;
    clearInterval(timer);
    process.send({id, ok: true});
  }, 10);
  timer.unref();
});`);
  const bundle = { artifactHome: root, manager: root, node: process.execPath, cli, desktopControlVersion: 1 } as const;
  const installed = vi.fn(async (): Promise<typeof bundle> => bundle);
  const control = new ManagedTunnelControl(installed, () => home, preference);
  const readTrace = async () => (await readFile(trace, "utf8")).trimEnd().split("\n").map(line => JSON.parse(line));
  let resumeInstallation: (() => void) | undefined;

  try {
    const start = control.control({ operation: "start" });
    await vi.waitFor(async () => expect(await readTrace()).toEqual([["start", originalHome]]));
    home = otherHome;
    await writeFile(started, "");
    expect(await start).toEqual({ status: "ok" });
    expect(await readFile(preference, "utf8")).toBe(JSON.stringify([originalHome, join(originalHome, "client-state")]));

    home = originalHome;
    installed.mockImplementationOnce(async () => {
      await new Promise<void>(resolve => { resumeInstallation = resolve; });
      return bundle;
    });
    control.watch();
    await vi.waitFor(() => expect(resumeInstallation).toBeTypeOf("function"));
    home = otherHome;
    resumeInstallation?.();
    expect(await control.control({ operation: "configuration" })).toEqual({ status: "ok" });
    expect(await readTrace()).toEqual([["start", originalHome], ["configuration", otherHome]]);
  } finally {
    resumeInstallation?.();
    control.dispose();
    await rm(root, { recursive: true, force: true, maxRetries: 6 });
  }
});

test("recovery of the default home is bound to its client state directory", async () => {
  const root = await mkdtemp(join(tmpdir(), "akra-desktop-state-recovery-"));
  const cli = join(root, "fixture.cjs");
  const trace = join(root, "operations");
  const preference = join(root, "intent");
  const firstState = join(root, "first-state");
  const secondState = join(root, "second-state");
  vi.stubEnv("APPDATA", root);
  vi.stubEnv("HOME", root);
  vi.stubEnv("XDG_CONFIG_HOME", root);
  vi.stubEnv("TUNNEL_CLIENT_STATE_DIR", firstState);
  const home = resolveTunnelHome({ ...process.env, AKRA_TUNNEL_HOME: undefined }, root);
  const bundle = { artifactHome: root, manager: root, node: process.execPath, cli, desktopControlVersion: 1 } as const;
  const control = new ManagedTunnelControl(async () => bundle, () => home, preference);
  const operations = async () => (await readFile(trace, "utf8")).trimEnd().split("\n").map(line => JSON.parse(line) as [string, string]);

  try {
    await writeFile(cli, `const {appendFileSync} = require("node:fs");
process.on("message", ({id, operation}) => {
  appendFileSync(${JSON.stringify(trace)}, JSON.stringify([operation, process.env.TUNNEL_CLIENT_STATE_DIR]) + "\\n");
  process.send({id, ok: true});
});`);
    expect(await control.control({ operation: "start" })).toEqual({ status: "ok" });

    vi.stubEnv("TUNNEL_CLIENT_STATE_DIR", secondState);
    control.watch();
    expect(await control.control({ operation: "configuration" })).toEqual({ status: "ok" });
    expect(await operations()).toEqual([["start", firstState], ["configuration", secondState]]);

    vi.stubEnv("TUNNEL_CLIENT_STATE_DIR", firstState);
    control.setPowerHold("suspended", false);
    expect(await control.control({ operation: "configuration" })).toEqual({ status: "ok" });
    expect((await operations()).slice(2)).toEqual([["recover", firstState], ["configuration", firstState]]);
  } finally {
    control.dispose();
    vi.unstubAllEnvs();
    await rm(root, { recursive: true, force: true, maxRetries: 6 });
  }
});
