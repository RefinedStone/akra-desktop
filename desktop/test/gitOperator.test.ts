import { EventEmitter } from "node:events";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

import type { IpcMainInvokeEvent } from "electron";
import { expect, it, vi } from "vitest";

const { execute, fromWebContents } = vi.hoisted(() => ({ execute: vi.fn(), fromWebContents: vi.fn() }));
vi.mock("node:child_process", async (original) => ({ ...await original<typeof import("node:child_process")>(), execFile: execute }));
vi.mock("electron", () => ({ BrowserWindow: { fromWebContents } }));

import { resolveGatewayLaunchContext } from "../src/main/gatewayEndpoint";
import { gitOperator } from "../src/main/gitOperator";

it("runs the Gateway bundled with an installed app", async () => {
  const install = mkdtempSync(join(tmpdir(), "akra-installed-"));
  try {
    // packaging/package.mjs 가 만드는 배치이다: `resources/app.asar` 와 `resources/bin/akra-gateway`.
    const resources = join(install, "resources");
    const gateway = join(resources, "bin", process.platform === "win32" ? "akra-gateway.exe" : "akra-gateway");
    mkdirSync(join(resources, "bin"), { recursive: true });
    writeFileSync(gateway, "", { mode: 0o755 });
    const launch = await resolveGatewayLaunchContext(resolve(resources, "app.asar", ".."), {
      env: { PATH: "", AKRA_HOME: install, AKRA_GATEWAY_ENDPOINT: "fixture" }, cwd: install, resourcesDir: resources,
    });
    const frame = {};
    const sender = Object.assign(new EventEmitter(), { mainFrame: frame, isDestroyed: () => false });
    fromWebContents.mockReturnValue({ webContents: sender, isDestroyed: () => false });
    execute.mockImplementation((_file, _args, _options, done) => done(null, { stdout: "main\n", stderr: "" }));

    const event = { sender, senderFrame: frame } as unknown as IpcMainInvokeEvent;
    expect(await gitOperator(event, launch, { cwd: install, action: "list", branch: undefined })).toBe("main");
    expect(execute.mock.calls[0]!.slice(0, 2)).toEqual([gateway, ["git-operator", "protect", "list"]]);
    expect(execute.mock.calls[0]![2]).toMatchObject({ cwd: install, env: launch.env });

    execute.mockImplementation((file, _args, _options, done) => done(Object.assign(new Error(`Command failed: ${file}\nrefused`), { stderr: "refused\n" })));
    await expect(gitOperator(event, launch, { cwd: install, action: "list", branch: undefined })).rejects.toThrow(/^refused$/);
  } finally {
    rmSync(install, { recursive: true, force: true });
  }
});
