import { mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, test, vi } from "vitest";
import { ManagedTunnelControl, parseTunnelControlRequest } from "../src/main/managedTunnelControl";

test("only accepts the renderer operations and their typed settings", () => {
  expect(parseTunnelControlRequest({ operation: "recover" })).toBeNull();
  expect(parseTunnelControlRequest({ operation: "configure", tunnelId: "fixture", runtimeApiKey: [] })).toBeNull();
  expect(parseTunnelControlRequest({ operation: "start", id: 99 })).toEqual({ operation: "start" });
});

test("serializes start and stop and resumes recovery after both power holds release", async () => {
  const root = await mkdtemp(join(tmpdir(), "akra-desktop-control-"));
  const cli = join(root, "fixture.cjs");
  const preference = join(root, "intent");
  const trace = join(root, "operations");
  const home = join(root, "home");
  await writeFile(cli, `const {appendFileSync} = require('node:fs');
process.on('message', ({id, operation}) => {
  appendFileSync(${JSON.stringify(trace)}, operation + '\\n');
  process.send({id, ok: true});
});`);
  const control = new ManagedTunnelControl(async () => ({
    artifactHome: join(root, "bundle"), manager: root, node: process.execPath, cli, desktopControlVersion: 1,
  }), () => home, preference);
  try {
    expect(await Promise.all([control.control({ operation: "start" }), control.control({ operation: "stop" })]))
      .toEqual([{ status: "ok" }, { status: "ok" }]);
    await expect(readFile(preference, "utf8")).rejects.toMatchObject({ code: "ENOENT" });
    expect(await control.control({ operation: "start" })).toEqual({ status: "ok" });
    expect(await readFile(preference, "utf8")).toBe(home);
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
  } finally {
    control.dispose();
    await rm(root, { recursive: true, force: true, maxRetries: 6 });
  }
});
