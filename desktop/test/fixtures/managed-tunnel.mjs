import { copyFile, link, mkdir, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";

export async function stageManagedTunnel({ trace, receipt, runtimeStore }) {
  const sha256 = "0".repeat(64);
  const sourceCommit = "1".repeat(40);
  const installed = join(runtimeStore, sha256);
  const nodeEntry = process.platform === "win32" ? "manager/node/node.exe" : "manager/node/node";
  const managerEntry = "manager/dist/cli.js";
  const entries = [
    nodeEntry, managerEntry,
    process.platform === "win32" ? "home/bin/tunnel-client.exe" : "home/bin/tunnel-client",
    "home/runtime/cokacremote/dist/src/stdio-server.js",
  ];
  for (const entry of entries) {
    const path = join(installed, entry);
    await mkdir(dirname(path), { recursive: true });
    if (entry === nodeEntry) await link(process.execPath, path).catch(() => copyFile(process.execPath, path));
    else await writeFile(path, "");
  }
  const manifest = { schemaVersion: 1, sourceCommit, platform: process.platform, architecture: process.arch };
  await writeFile(receipt, JSON.stringify({ ...manifest, source: "fixture.tar.gz", sha256, bytes: 1 }));
  await writeFile(join(installed, "bundle.json"), JSON.stringify({
    ...manifest, nodeEntry, managerEntry, desktopControlVersion: 1, desktopManagedOwnershipVersion: 1,
  }));
  const fixtureProcess = [
    'const { appendFileSync, existsSync, rmSync, writeFileSync } = require("node:fs");',
    'const { join } = require("node:path");',
    'const intent = join(process.env.AKRA_TUNNEL_HOME, "owned");',
    'const external = join(process.env.AKRA_TUNNEL_HOME, "external");',
    'if (process.argv[2] !== "desktop-managed-control") process.exit(3);',
    'process.on("message", ({ id, operation }) => {',
    '  appendFileSync(' + JSON.stringify(trace) + ', operation + "\\n");',
    '  if (operation === "start") writeFileSync(intent, "1");',
    '  if (operation === "stop") rmSync(intent, { force: true });',
    '  const running = existsSync(intent);',
    '  process.send(operation === "status" ? { id, ok: true, running, ready: running, owner: existsSync(external) ? "external" : running ? "akra" : "available" } : { id, ok: true });',
    '});',
  ].join("\n");
  await writeFile(join(installed, managerEntry), fixtureProcess);
}
