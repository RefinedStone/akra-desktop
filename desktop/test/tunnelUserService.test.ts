import { EventEmitter } from "node:events";
import { mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, expect, test, vi } from "vitest";
import { ManagedTunnelBundle, type InstalledBundle } from "../src/main/managedTunnelBundle";
import { openTunnelUserService, type TunnelUserService } from "../src/tunnel-service/service";

const roots: string[] = [];
const services: TunnelUserService[] = [];
afterEach(async () => {
  await Promise.all(services.splice(0).map(service => service.close()));
  vi.restoreAllMocks();
  await Promise.all(roots.splice(0).map(root => rm(root, { recursive: true, force: true, maxRetries: 6 })));
});

class Power extends EventEmitter {
  getSystemIdleState(): "active" { return "active"; }
}

async function fixture() {
  const root = await mkdtemp(join(tmpdir(), "akra-tunnel-user-service-"));
  roots.push(root);
  const cli = join(root, "worker.cjs");
  const trace = join(root, "trace");
  await writeFile(cli, [
    "const { appendFileSync, existsSync, writeFileSync, rmSync } = require('node:fs');",
    "const { join } = require('node:path');",
    "const intent = join(process.env.AKRA_TUNNEL_HOME, 'fixture-owned');",
    "if (process.argv[2] !== 'desktop-managed-control') process.exit(1);",
    "process.on('message', ({ id, operation }) => {",
    "  appendFileSync(" + JSON.stringify(trace) + ", JSON.stringify([operation, process.env.AKRA_TUNNEL_HOME, existsSync(intent)]) + '\\n');",
    "  if (operation === 'start') writeFileSync(intent, '1');",
    "  if (operation === 'stop') rmSync(intent, { force: true });",
    "  const owned = existsSync(intent);",
    "  process.send(operation === 'status' ? { id, ok: true, owner: owned ? 'akra' : 'available', running: owned, ready: owned } : { id, ok: true });",
    "});",
  ].join("\n"));
  const bundle: InstalledBundle = {
    artifactHome: root, manager: root, node: process.execPath, cli,
    desktopControlVersion: 1, desktopManagedOwnershipVersion: 1,
  };
  const installed = vi.spyOn(ManagedTunnelBundle.prototype, "installed").mockResolvedValue(bundle);
  const install = vi.spyOn(ManagedTunnelBundle.prototype, "install");
  const entries = async () => (await readFile(trace, "utf8").catch(() => "")).trim().split("\n").filter(Boolean)
    .map(line => JSON.parse(line) as [string, string, boolean]);
  async function open(home: string, power = new Power()) {
    const service = await openTunnelUserService({ location: "managed", home, receipt: "", runtimeStore: "" }, power);
    services.push(service);
    return { service, power };
  }
  return { root, open, entries, installed, install, bundle };
}

test("retains a profile for one supervisor and recovers once after both holds lift", async () => {
  const { root, open, entries } = await fixture();
  const home = join(root, "one");
  const { service, power } = await open(home);
  const { service: duplicate } = await open(home);
  const { service: other } = await open(join(root, "two"));

  expect(await duplicate.control({ operation: "start" })).toEqual({ status: "busy" });
  expect(await service.control({ operation: "start" })).toEqual({ status: "ok" });
  expect(await other.status()).toMatchObject({ status: "ok", owner: "available" });
  expect(await service.status()).toMatchObject({ status: "ok", owner: "akra" });
  const count = async () => (await entries()).filter(([op, profile, owned]) => op === "recover" && profile === home && owned).length;

  power.emit("lock-screen");
  power.emit("suspend");
  power.emit("resume");
  await service.status();
  expect(await count()).toBe(0);
  power.emit("unlock-screen");
  power.emit("resume");
  power.emit("unlock-screen");
  await service.status();
  expect(await count()).toBe(1);
  expect((await entries()).filter(([op, profile]) => op === "start").map(([, profile]) => profile)).toEqual([home]);
});

test("reopens the same profile after supervisor exit and a stopped profile stays stopped", async () => {
  const { root, open, entries } = await fixture();
  const home = join(root, "profile");
  const { service: first } = await open(home);
  expect(await first.control({ operation: "start" })).toEqual({ status: "ok" });
  await first.close();

  const { service: second } = await open(home);
  expect(await second.status()).toMatchObject({ owner: "akra" });
  expect((await entries()).some(([op, profile, owned]) => op === "recover" && profile === home && owned)).toBe(true);
  expect(await second.control({ operation: "stop" })).toEqual({ status: "ok" });
  await second.close();

  const { service: third } = await open(home);
  expect(await third.status()).toMatchObject({ owner: "available" });
  expect((await entries()).at(-2)).toEqual(["recover", home, false]);
});

test("remote and external selections cannot install or run a local worker", async () => {
  const { installed, install, entries } = await fixture();
  for (const location of ["remote", "external"] as const) {
    const service = await openTunnelUserService({ location }, new Power());
    services.push(service);
    expect(await service.status()).toEqual({ status: "ok", owner: location, running: null, ready: null });
    expect(await service.control({ operation: "start" })).toEqual({ status: location === "remote" ? "unavailable" : "external" });
  }
  expect(installed).not.toHaveBeenCalled();
  expect(install).not.toHaveBeenCalled();
  expect(await entries()).toEqual([]);
});

test("an older installed bundle cannot silently fall back to unowned control", async () => {
  const { root, open, entries, installed, bundle } = await fixture();
  installed.mockResolvedValue({ ...bundle, desktopManagedOwnershipVersion: undefined });
  const { service } = await open(join(root, "old"));
  expect(await service.control({ operation: "start" })).toEqual({ status: "unavailable" });
  expect(await service.status()).toEqual({ status: "unavailable" });
  expect(await entries()).toEqual([]);
});
