import { spawn } from "node:child_process";
import { once } from "node:events";
import { mkdir, mkdtemp, realpath, rm, writeFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { basename, dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { build } from "vite";

const desktop = fileURLToPath(new URL("../../", import.meta.url));
const source = fileURLToPath(new URL("./delegated-chat.electron.mjs", import.meta.url));
const electron = createRequire(import.meta.url)("electron");
await mkdir(join(desktop, "out"), { recursive: true });
const parent = await realpath(join(desktop, "out"));
const outDir = await mkdtemp(join(parent, ".akra-chat-window-fixture-"));

try {
  await build({
    configFile: false,
    root: desktop,
    logLevel: "error",
    build: {
      ssr: source,
      outDir,
      rollupOptions: { external: ["electron"], output: { format: "cjs", entryFileNames: "fixture.cjs" } },
    },
  });
  await writeFile(join(outDir, "package.json"), JSON.stringify({ name: "akra-chat-window-fixture", main: "fixture.cjs" }));
  const env = Object.fromEntries(Object.entries(process.env).filter(([name]) => !["ELECTRON_RUN_AS_NODE", "NODE_OPTIONS"].includes(name.toUpperCase())));
  const child = spawn(electron, [outDir, ...process.argv.slice(2)], {
    cwd: desktop, env, stdio: ["ignore", "inherit", "inherit", "ipc"], windowsHide: true, timeout: 16_000, killSignal: "SIGKILL",
  });
  const [code] = await once(child, "exit");
  process.exitCode = code ?? 1;
} finally {
  const output = await realpath(outDir);
  if (dirname(output) === parent && basename(output).startsWith(".akra-chat-window-fixture-")) {
    await rm(output, { recursive: true, force: true, maxRetries: 6 });
  }
}
