import { cp, mkdir } from "node:fs/promises";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import { installedCoreContractSha256 } from "akra-tunnel-core/tunnel";

export async function installFixtureCore(runtime: string): Promise<string> {
  const source = dirname(createRequire(import.meta.url).resolve("akra-tunnel-core/protocol"));
  const destination = join(runtime, "node_modules", "akra-tunnel-core");
  await mkdir(destination, { recursive: true });
  for (const file of ["package.json", "protocol.mjs", "activity.mjs"]) {
    await cp(join(source, file), join(destination, file));
  }
  // The core contract fingerprint also covers the exported legacy engine modules.
  await cp(join(source, "legacy", "engine"), join(destination, "legacy", "engine"), { recursive: true });
  return installedCoreContractSha256(runtime);
}
