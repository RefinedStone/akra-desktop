import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";
const desktop = fileURLToPath(new URL("../../", import.meta.url));
export function contractTypeErrors(source: string, lines: readonly string[]): string {
  const directory = mkdtempSync(resolve(tmpdir(), "akra-work-types-"));
  try {
    writeFileSync(resolve(directory, "projectContext.ts"), readFileSync(resolve(desktop, "src/shared/projectContext.ts"), "utf8"));
    writeFileSync(resolve(directory, "samples.ts"), [readFileSync(resolve(desktop, `src/shared/${source}.ts`), "utf8"), ...lines].join("\n"));
    writeFileSync(resolve(directory, "tsconfig.json"), JSON.stringify({
      compilerOptions: { strict: true, noEmit: true, skipLibCheck: true, target: "ES2023", types: [] }, files: ["samples.ts"],
    }));
    const result = spawnSync(process.execPath, [resolve(desktop, "node_modules/typescript/bin/tsc"), "-p", directory, "--pretty", "false"], { cwd: directory, encoding: "utf8", timeout: 20_000 });
    if (result.error) throw result.error;
    return result.stdout + result.stderr;
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
}
