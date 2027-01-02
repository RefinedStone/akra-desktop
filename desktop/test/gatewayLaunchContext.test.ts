import { beforeEach, describe, expect, it, vi } from "vitest";

const { execute, locate, spawn } = vi.hoisted(() => ({ execute: vi.fn(), locate: vi.fn(), spawn: vi.fn() }));
vi.mock("node:child_process", () => ({ execFile: execute, spawn }));
vi.mock("../src/main/gatewayExecutablePath", () => ({ resolveGatewayExecutablePath: locate }));

import { resolveGatewayLaunchContext, startGatewayDaemon, webHostGatewayOptions } from "../src/main/gatewayEndpoint";

type Done = (error: Error | null, stdout: string, stderr: string) => void;
const endpoint = "\\\\.\\pipe\\akra-gateway-S-1-5-21-1-2-3-1000-" + "a".repeat(64);
const binary = "C:/Akra/akra-gateway.exe";
const env = () => ({ USERPROFILE: "C:/Users/fixture", AKRA_HOME: "C:/profiles/one", AKRA_GATEWAY_BIN: binary });
beforeEach(() => {
  spawn.mockReset().mockReturnValue({ on: vi.fn(), unref: vi.fn() });
  locate.mockReset().mockImplementation((command: string) => command);
  execute.mockReset().mockImplementation((_command: string, _args: string[], _options: unknown, done: Done) => {
    queueMicrotask(() => done(null, endpoint + "\n", ""));
    return {};
  });
});

describe("supervised Web Host startup", () => {
  async function forwarded(target: string, owner = "1") {
    const launch = await resolveGatewayLaunchContext("C:/repo", {
      platform: "win32", cwd: "C:/launch",
      env: { ...env(), AKRA_WEB_HOST_RUNTIME_OWNER: owner, akra_gateway_endpoint: target },
    });
    return webHostGatewayOptions(launch, "win32");
  }

  it("only gives the owner a launcher for the native profile, not another private pipe", async () => {
    const other = endpoint.slice(0, -1) + "b";
    expect(await forwarded(endpoint, "0")).toEqual({ endpoint, localControl: true });
    expect(execute).not.toHaveBeenCalled();
    expect(await forwarded(other)).toEqual({ endpoint: other, localControl: true });
    expect(await forwarded(endpoint)).toEqual({ endpoint, localControl: true, startDaemon: expect.any(Function) });
    expect(execute).toHaveBeenCalledTimes(2);
    for (const [command, args, options] of execute.mock.calls) {
      expect(command).toBe(binary);
      expect(args).toEqual(["--print-endpoint"]);
      expect(options.env).not.toHaveProperty("AKRA_GATEWAY_ENDPOINT");
      expect(options.env.AKRA_HOME).toBe("C:/profiles/one");
    }
  });

  it("never starts a daemon if native discovery fails or a different Unix profile is forwarded", async () => {
    execute.mockImplementationOnce((_cmd: string, _args: string[], _options: unknown, done: Done) => {
      done(new Error("lookup failed"), "", "");
    });
    expect((await forwarded(endpoint)).startDaemon).toBeUndefined();
    const launch = await resolveGatewayLaunchContext("/repo", {
      platform: "linux", env: { AKRA_HOME: "/profiles/one", AKRA_WEB_HOST_RUNTIME_OWNER: "1",
        AKRA_GATEWAY_ENDPOINT: "/profiles/two/run/gateway.sock" },
    });
    expect((await webHostGatewayOptions(launch, "linux")).startDaemon).toBeUndefined();
  });
});

describe("native Gateway launch context", () => {
  it("marks only a started Windows daemon and leaves the captured profile unchanged", async () => {
    const launch = await resolveGatewayLaunchContext("C:/repo", { platform: "win32", cwd: "C:/launch", env: env() });
    startGatewayDaemon(launch, "win32");
    startGatewayDaemon(launch, "linux");
    expect(spawn.mock.calls[0]?.[2].env).toEqual({ ...env(), AKRA_DESKTOP_GATEWAY: "1" });
    expect(spawn.mock.calls[1]?.[2].env).toEqual(env());
    expect(launch.env).toEqual(env());
    expect(execute.mock.calls[0]?.[2].env).toEqual(env());
  });

  it("captures the chosen binary, case-insensitive Windows environment and cwd before async lookup", async () => {
    let complete!: Done;
    execute.mockImplementation((_command: string, _args: string[], _options: unknown, done: Done) => { complete = done; return {}; });
    locate.mockReturnValue("C:/installed/akra-gateway.exe");
    const original = { userprofile: "C:/Users/fixture", Akra_Home: "C:/profiles/one", akra_gateway_bin: binary, Path: "C:/installed", SystemRoot: "C:/Windows" };
    const controller = new AbortController();
    const pending = resolveGatewayLaunchContext("C:/repo", { platform: "win32", env: original, cwd: "C:/launch", signal: controller.signal });
    expect(execute).toHaveBeenCalledOnce();
    original.Akra_Home = "C:/profiles/two";
    original.akra_gateway_bin = "C:/other/akra-gateway.exe";
    original.Path = "C:/other";
    complete(null, endpoint + "\r\n", "");
    const launch = await pending;
    expect(launch).toEqual({
      executable: "C:/installed/akra-gateway.exe", endpoint, cwd: "C:/launch",
      env: { USERPROFILE: "C:/Users/fixture", AKRA_HOME: "C:/profiles/one", AKRA_GATEWAY_BIN: binary, PATH: "C:/installed", SYSTEMROOT: "C:/Windows" },
    });
    expect(Object.isFrozen(launch)).toBe(true);
    expect(Object.isFrozen(launch.env)).toBe(true);
    expect(locate).toHaveBeenCalledWith(binary, "win32", launch.env, launch.cwd);
    expect(execute).toHaveBeenCalledWith(launch.executable, ["--print-endpoint"], {
      encoding: "utf8", env: launch.env, cwd: launch.cwd, signal: controller.signal,
      windowsHide: true, timeout: 5_000, maxBuffer: 1_024, killSignal: "SIGKILL",
    }, expect.any(Function));
    expect(locate).toHaveBeenCalledOnce();
  });

  it("keeps Unix socket selection and environment case without invoking a helper", async () => {
    const original = { HOME: "/home/fixture", AKRA_HOME: "/profiles/one", akra_home: "/ignored", AKRA_GATEWAY_BIN: "/opt/akra/gateway" };
    const launch = await resolveGatewayLaunchContext("/repo", { platform: "linux", env: original, cwd: "/launch" });
    expect(launch.endpoint.replaceAll("\\", "/")).toBe("/profiles/one/run/gateway.sock");
    expect(launch.env).toEqual(original);
    expect(launch.env).not.toBe(original);
    expect(execute).not.toHaveBeenCalled();
  });

  it("keeps an explicit fixture endpoint even without an installed binary or valid profile", async () => {
    locate.mockReturnValue(null);
    const launch = await resolveGatewayLaunchContext("C:/repo", {
      platform: "win32", cwd: "C:/launch", env: { akra_gateway_endpoint: "\\\\.\\pipe\\fixture", akra_home: "", akra_gateway_bin: "fixture.exe" },
    });
    expect(launch.endpoint).toBe("\\\\.\\pipe\\fixture");
    expect(execute).not.toHaveBeenCalled();
  });

  it("does not query or connect when no selected Windows executable can be resolved", async () => {
    locate.mockReturnValue(null);
    const connect = vi.fn();
    await expect(resolveGatewayLaunchContext("C:/repo", { platform: "win32", env: env(), cwd: "C:/launch" }).then(connect))
      .rejects.toThrow(/업데이트.*다시 시작/);
    expect(execute).not.toHaveBeenCalled();
    expect(connect).not.toHaveBeenCalled();
  });

  it.each(["unsupported --print-endpoint", "ETIMEDOUT", "ERR_CHILD_PROCESS_STDIO_MAXBUFFER", "AbortError"])(
    "fails closed on %s without exposing helper diagnostics or returning a legacy endpoint", async (reason) => {
      execute.mockImplementation((_command: string, _args: string[], _options: unknown, done: Done) => {
        queueMicrotask(() => done(new Error(reason + " private diagnostic"), "", "private diagnostic"));
        return {};
      });
      const connect = vi.fn();
      const outcome = resolveGatewayLaunchContext("C:/repo", { platform: "win32", env: env(), cwd: "C:/launch" }).then(connect);
      await expect(outcome).rejects.toThrow(/업데이트.*다시 시작/);
      await expect(outcome).rejects.not.toThrow("private diagnostic");
      expect(connect).not.toHaveBeenCalled();
      expect(execute).toHaveBeenCalledOnce();
    },
  );

  it("does not connect even when an old helper exits successfully with a SID-only pipe", async () => {
    execute.mockImplementation((_command: string, _args: string[], _options: unknown, done: Done) => {
      queueMicrotask(() => done(null, "\\\\.\\pipe\\akra-gateway-S-1-5-21-1-2-3-1000\n", ""));
      return {};
    });
    const connect = vi.fn();
    await expect(resolveGatewayLaunchContext("C:/repo", { platform: "win32", env: env(), cwd: "C:/launch" }).then(connect))
      .rejects.toThrow(/업데이트.*다시 시작/);
    expect(connect).not.toHaveBeenCalled();
  });
});
