import { mkdtempSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";

// @ts-expect-error -- plain ESM build preflight without declarations
import { verifyTunnelCoreDependency } from "../scripts/verify-tunnel-core.mjs";

const wanted = "a".repeat(40);
const stale = "b".repeat(40);
const fixtures: string[] = [];
function fixture(actual = wanted, exports = "export function resolveTunnelHome() {}; export function resolveTunnelClientState() {};") {
  const root = mkdtempSync(join(tmpdir(), "akra-core-check-"));
  fixtures.push(root);
  const modules = join(root, "node_modules");
  const core = join(modules, "akra-tunnel-core");
  mkdirSync(core, { recursive: true });
  const entry = (sha: string, transport: string) => ({
    packages: { "node_modules/akra-tunnel-core": {
      version: "0.2.2", resolved: transport + "#" + sha, integrity: "sha512-fixture",
    } },
  });
  const writeJson = (path: string, value: unknown) => writeFileSync(path, JSON.stringify(value));
  writeJson(join(root, "package.json"), { name: "test" });
  writeJson(join(root, "package-lock.json"), entry(wanted, "git+https://github.com/RefinedStone/akra-tunnel-core.git"));
  writeJson(join(modules, ".package-lock.json"), entry(actual, "git+ssh://git@github.com/RefinedStone/akra-tunnel-core.git"));
  writeJson(join(core, "package.json"), { name: "akra-tunnel-core", version: "0.2.2", exports: { "./tunnel": "./tunnel.mjs" } });
  writeFileSync(join(core, "tunnel.mjs"), exports);
  return root;
}
afterEach(() => { for (const root of fixtures.splice(0)) rmSync(root, { recursive: true, force: true }); });

describe("Tunnel Core build contract", () => {
  it("accepts the exact installed git revision even if npm rewrites HTTPS to SSH", async () => {
    await expect(verifyTunnelCoreDependency(fixture())).resolves.toBeUndefined();
  });
  it("rejects stale git revisions with the same semver", async () => {
    await expect(verifyTunnelCoreDependency(fixture(stale))).rejects.toThrow(/git revision mismatch.*npm ci/);
  });
  it("rejects missing runtime exports even if npm's installed lock claims the right revision", async () => {
    await expect(verifyTunnelCoreDependency(fixture(wanted, "export const TUNNEL_RUNTIME_SCHEMA_VERSION = 24;")))
      .rejects.toThrow(/missing required runtime exports.*npm ci/);
  });
  it("does not trust an installation without the installed lock", async () => {
    const root = fixture();
    rmSync(join(root, "node_modules", ".package-lock.json"));
    await expect(verifyTunnelCoreDependency(root)).rejects.toThrow(/npm ci/);
  });
});
