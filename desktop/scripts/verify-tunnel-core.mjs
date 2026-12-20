import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { join } from "node:path";
import { pathToFileURL } from "node:url";

const CORE = "node_modules/akra-tunnel-core";
const commit = (entry) => entry?.resolved?.match(/#([a-f0-9]{40})$/i)?.[1]?.toLowerCase();
const readJson = (path) => JSON.parse(readFileSync(path, "utf8"));

/** npm's installed lock distinguishes git revisions that share one semver.
 * Verify both the revision and the exports before Vite can bundle stale CJS imports. */
export async function verifyTunnelCoreDependency(desktopRoot) {
  let detail = "cannot read the installed Tunnel Core contract";
  try {
    const expected = readJson(join(desktopRoot, "package-lock.json")).packages[CORE];
    const installed = readJson(join(desktopRoot, "node_modules", ".package-lock.json")).packages[CORE];
    const wanted = commit(expected);
    const actual = commit(installed);
    if (!wanted || actual !== wanted || expected.version !== installed?.version ||
        (expected.integrity && expected.integrity !== installed?.integrity)) {
      detail = "git revision mismatch (expected " + (wanted?.slice(0, 12) ?? "unknown") +
        ", installed " + (actual?.slice(0, 12) ?? "unknown") + ")";
      throw new Error(detail);
    }
    detail = "installed Tunnel Core is missing required runtime exports";
    const require = createRequire(join(desktopRoot, "package.json"));
    const api = await import(pathToFileURL(require.resolve("akra-tunnel-core/tunnel")).href);
    if (typeof api.resolveTunnelHome !== "function" || typeof api.resolveTunnelClientState !== "function") {
      throw new Error(detail);
    }
  } catch {
    // Never proceed to a build that silently drops the delegated ChatGPT driver.
    throw new Error("Akra Desktop: " + detail + ". Run npm ci in desktop/ and rebuild.");
  }
}
