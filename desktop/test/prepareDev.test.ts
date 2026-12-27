import { mkdirSync, mkdtempSync, rmSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, dirname, join } from "node:path";

import { describe, expect, it } from "vitest";

// @ts-expect-error -- plain ESM script without type declarations
import { cargoEnvironment, electronBinaryReady, gatewayBuildSkipReason, outdatedGateway } from "../scripts/prepare-dev.mjs";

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

  it("tells when the Gateway that the app would start is older than the Rust sources", () => {
    const repository = mkdtempSync(join(tmpdir(), "akra-prepare-"));
    const exe = process.platform === "win32" ? ".exe" : "";
    const write = (path: string, at: number) => {
      mkdirSync(dirname(join(repository, path)), { recursive: true });
      writeFileSync(join(repository, path), "");
      utimesSync(join(repository, path), at, at);
    };
    const old = () => outdatedGateway(repository)?.path;
    try {
      for (const path of ["Cargo.toml", "Cargo.lock", "src/lib.rs", "crates/a/src/lib.rs"]) write(path, 1_000);
      expect(old()).toBeUndefined();
      const debug = `target/debug/akra-gateway${exe}`, release = `target/release/akra-gateway${exe}`;
      write(release, 900);
      expect(old()).toBe(join(repository, release));
      write(debug, 2_000);
      expect(old()).toBeUndefined();
      write("crates/a/src/deep/new.rs", 3_000);
      expect(old()).toBe(join(repository, debug));
      write(release, 4_000);
      expect(old()).toBeUndefined();
    } finally {
      rmSync(repository, { recursive: true, force: true });
    }
  });

  it("builds akra-gateway unless the app is pointed at another gateway", () => {
    expect(gatewayBuildSkipReason({})).toBeNull();
    expect(gatewayBuildSkipReason({ AKRA_GATEWAY_ENDPOINT: "/tmp/fake.sock" })).toMatch(/AKRA_GATEWAY_ENDPOINT/);
    expect(gatewayBuildSkipReason({ AKRA_GATEWAY_BIN: "/opt/gw" })).toMatch(/AKRA_GATEWAY_BIN/);
    expect(gatewayBuildSkipReason({ AKRA_DESKTOP_BLUEPRINT: "1" })).toMatch(/AKRA_DESKTOP_BLUEPRINT/);
  });
});
