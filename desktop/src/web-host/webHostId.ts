import { randomUUID } from "node:crypto";
import { readFileSync, writeFileSync } from "node:fs";

/**
 * The identity of this Web Host profile. It outlives the process, so a turn sent before a restart can still be
 * stopped. Without a stored identity the host offers no bound stop.
 */
export function webHostId(path: string): string | undefined {
  try {
    const saved = readFileSync(path, "utf8").trim();
    if (/^[a-f0-9]{8}(?:-[a-f0-9]{4}){3}-[a-f0-9]{12}$/.test(saved)) return saved;
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code !== "ENOENT") return undefined;
  }
  try {
    const id = randomUUID();
    writeFileSync(path, id + "\n", { encoding: "utf8", mode: 0o600 });
    return id;
  } catch {
    return undefined;
  }
}
