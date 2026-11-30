import { accessSync, chmodSync, constants, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, posix, win32 } from "node:path";
import { describe, expect, it } from "vitest";
import { resolveGatewayExecutablePath } from "../src/main/gatewayExecutablePath";

describe("private helper executable resolution", () => {
  it("pins a PATH-installed gateway before switching to a workspace", () => {
    const paths = new Set(["/opt/akra/bin/akra-gateway"]);
    expect(resolveGatewayExecutablePath("akra-gateway", "linux", { PATH: "/missing:/opt/akra/bin" }, "/desktop", p => paths.has(p)))
      .toBe("/opt/akra/bin/akra-gateway");
  });

  it("resolves an explicit relative override against Desktop main cwd", () => {
    const expected = posix.resolve("/desktop", "tools/gateway");
    expect(resolveGatewayExecutablePath("tools/gateway", "linux", {}, "/desktop", p => p === expected)).toBe(expected);
    expect(resolveGatewayExecutablePath("/opt/gateway", "linux", {}, "/desktop", p => p === "/opt/gateway")).toBe("/opt/gateway");
  });

  it("uses Windows Path case and exe suffix without a shell or implicit workspace lookup", () => {
    const expected = win32.join("C:/Program Files/Akra", "akra-gateway.exe");
    expect(resolveGatewayExecutablePath("akra-gateway", "win32", { Path: "C:/missing;\"C:/Program Files/Akra\"" }, "C:/desktop", p => p === expected)).toBe(expected);
    expect(resolveGatewayExecutablePath("akra-gateway.exe", "win32", { PATH: "C:/Program Files/Akra" }, "C:/desktop", p => p === expected)).toBe(expected);
    expect(resolveGatewayExecutablePath("akra-gateway", "win32", {}, "C:/untrusted-workspace", () => true)).toBeNull();
  });

  it("fails closed when the selected executable cannot be found", () => {
    expect(resolveGatewayExecutablePath("missing", "linux", { PATH: "/bin" }, "/desktop", () => false)).toBeNull();
    expect(resolveGatewayExecutablePath("", "linux", {}, "/desktop", () => true)).toBeNull();
    expect(resolveGatewayExecutablePath("C:relative", "win32", {}, "C:/desktop", () => true)).toBeNull();
  });

  it("requires a real executable file rather than a directory", () => {
    const directory = mkdtempSync(join(tmpdir(), "akra-helper-path-"));
    try {
      const file = join(directory, process.platform === "win32" ? "akra-gateway.exe" : "akra-gateway");
      writeFileSync(file, "fixture");
      chmodSync(file, 0o700);
      accessSync(file, constants.X_OK);
      expect(resolveGatewayExecutablePath(file)).toBe(file);
      expect(resolveGatewayExecutablePath(directory)).toBeNull();
    } finally {
      rmSync(directory, { recursive: true, force: true });
    }
  });
});
