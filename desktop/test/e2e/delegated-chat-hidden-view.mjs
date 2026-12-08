// Runs the real delegated chat view in a hidden Electron window against a local fixture page. Never chatgpt.com.
import { spawn } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { build } from "vite";

const require = createRequire(import.meta.url);
await build({
  configFile: false,
  logLevel: "warn",
  build: {
    outDir: "out/delegated-chat-qa",
    lib: {
      entry: { window: "src/main/delegatedChatWindow.ts", page: "src/main/delegatedChatPage.ts" },
      formats: ["cjs"],
      fileName: (_format, name) => `${name}.cjs`,
    },
    rollupOptions: { external: ["electron"] },
  },
});
// Electron writes the partition while it quits, so the parent removes this profile.
const userData = mkdtempSync(join(tmpdir(), "akra-delegated-view-"));
const env = { ...process.env, AKRA_E2E_USER_DATA: userData };
delete env.ELECTRON_RUN_AS_NODE;
const child = spawn(require("electron"), ["test/e2e/delegatedChatHiddenView.cjs"], { env, stdio: "inherit" });
const timer = setTimeout(() => child.kill(), 60_000);
const done = (code) => { clearTimeout(timer); rmSync(userData, { recursive: true, force: true }); process.exitCode = code; };
child.once("error", (error) => { console.error(error); done(1); });
child.once("exit", (code) => done(code ?? 1));
