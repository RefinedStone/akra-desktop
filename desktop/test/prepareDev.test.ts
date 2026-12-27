import { delimiter, join } from "node:path";

import { describe, expect, it } from "vitest";

// @ts-expect-error -- plain ESM script without type declarations
import { cargoEnvironment, electronBinaryReady, gatewayBuildSkipReason } from "../scripts/prepare-dev.mjs";

describe("npm run dev preparation", () => {
  const root = join("/repo", "desktop", "node_modules", "electron");
  const pathFile = join(root, "path.txt");
  const binary = join(root, "dist", "Electron.app/Contents/MacOS/Electron");

  it("needs the Electron download when path.txt or the binary is missing", () => {
    expect(electronBinaryReady(root, () => false)).toBe(false);
    // check_node_surfaces.sh installs with ELECTRON_SKIP_BINARY_DOWNLOAD=1: no path.txt and no dist/.
    expect(electronBinaryReady(root, (path: string) => path === pathFile, () => "Electron.app/Contents/MacOS/Electron\n")).toBe(false);
  });

  it("accepts an Electron binary that install.js already fetched", () => {
    const files = new Set([pathFile, binary]);
    expect(electronBinaryReady(root, (path: string) => files.has(path), () => "Electron.app/Contents/MacOS/Electron")).toBe(true);
  });

  it("finds cargo in the rustup folders when it is not on PATH", () => {
    const exe = process.platform === "win32" ? "cargo.exe" : "cargo";
    const toolchains = join("/me", ".rustup", "toolchains"), bin = join(toolchains, "1.95.0-x86_64", "bin"), proxies = join("/me", ".cargo", "bin");
    const find = (env: object, ...folders: string[]) => cargoEnvironment(env, "1.95.0", "/me", (path: string) => folders.some((folder) => path === join(folder, exe)),
      (folder: string) => (folder === toolchains ? ["1.96.0-x86_64", "1.95.0-x86_64", "stable-x86_64"] : []));
    const env = { Path: ["/tools", proxies].join(delimiter), OTHER: "1" };
    expect(find(env, "/tools", bin)).toBe(env);
    // PATH 에 `.cargo/bin` 이 있어도 그 안에 cargo 가 없을 수 있다. 저장소가 정한 판만 쓴다.
    expect(find(env, bin, join(toolchains, "1.96.0-x86_64", "bin"))).toEqual({ Path: [bin, "/tools", proxies].join(delimiter), OTHER: "1" });
    expect(find({ PATH: "/tools" }, bin, proxies)).toEqual({ PATH: [proxies, "/tools"].join(delimiter) });
    expect(find(env, join(toolchains, "1.96.0-x86_64", "bin"))).toBeNull();
  });

  it("builds akra-gateway unless the app is pointed at another gateway", () => {
    expect(gatewayBuildSkipReason({})).toBeNull();
    expect(gatewayBuildSkipReason({ AKRA_GATEWAY_ENDPOINT: "/tmp/fake.sock" })).toMatch(/AKRA_GATEWAY_ENDPOINT/);
    expect(gatewayBuildSkipReason({ AKRA_GATEWAY_BIN: "/opt/gw" })).toMatch(/AKRA_GATEWAY_BIN/);
    expect(gatewayBuildSkipReason({ AKRA_DESKTOP_BLUEPRINT: "1" })).toMatch(/AKRA_DESKTOP_BLUEPRINT/);
  });
});
