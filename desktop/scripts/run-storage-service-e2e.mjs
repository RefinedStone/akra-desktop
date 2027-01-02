// Explicit cross-stack gate. The ordinary Node/Admin E2E suite does not need Rust.
import { spawn } from "node:child_process";
import { createInterface } from "node:readline";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const desktopRoot = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const repositoryRoot = resolve(desktopRoot, "..");
// The bridge test is in the root package and the CLI adapter test is in akra-outbound, so there are two executables.
async function buildFixtures() {
  const artifacts = {};
  const cargo = process.env.CARGO || (process.platform === "win32" ? "cargo.exe" : "cargo");
  const child = spawn(cargo, ["test", "--locked", "-p", "akra-ade", "-p", "akra-outbound",
    "--lib", "storage_desktop_fixture", "--no-run", "--message-format=json"], {
    cwd: repositoryRoot, env: process.env, stdio: ["ignore", "pipe", "inherit"],
  });
  createInterface({ input: child.stdout }).on("line", line => {
    let event;
    try { event = JSON.parse(line); } catch { console.error(line); return; }
    if (event.reason === "compiler-message" && event.message?.rendered) process.stderr.write(event.message.rendered);
    if (event.reason === "compiler-artifact" && event.profile?.test && event.target?.kind?.includes("lib") && event.executable) {
      const role = event.manifest_path.replaceAll("\\", "/").endsWith("crates/outbound/Cargo.toml") ? "cli" : "bridge";
      artifacts[role] = event.executable;
    }
  });
  const code = await new Promise((resolveExit, reject) => { child.once("error", reject); child.once("close", resolveExit); });
  if (code !== 0) throw new Error("storage fixture build failed: " + code);
  if (!artifacts.bridge || !artifacts.cli) throw new Error("expected a bridge and a CLI library test executable in Cargo JSON, got " + JSON.stringify(artifacts));
  return artifacts;
}

// Cargo reports the executable for its active target/platform. No target path, extension, or hash is assumed.
// An explicit override supports separately built artifacts, both of them; they must match the current source revision.
const { bridge: bridgeBin, cli: cliBin } = process.env.AKRA_STORAGE_FIXTURE_BIN
  ? { bridge: process.env.AKRA_STORAGE_FIXTURE_BIN, cli: process.env.AKRA_STORAGE_CLI_FIXTURE_BIN }
  : await buildFixtures();
const child = spawn(process.execPath, [...process.execArgv, join(desktopRoot, "test/e2e/storage-service-roundtrip.mjs")], {
  cwd: desktopRoot, stdio: "inherit",
  env: { ...process.env, AKRA_STORAGE_FIXTURE_BIN: bridgeBin, AKRA_STORAGE_CLI_FIXTURE_BIN: cliBin },
});
const code = await new Promise((resolveExit, reject) => { child.once("error", reject); child.once("close", resolveExit); });
if (code !== 0) throw new Error("storage service roundtrip failed: " + code);
