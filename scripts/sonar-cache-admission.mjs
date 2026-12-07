import { appendFileSync, readFileSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";

// Conservative local policy, not a claim about the repository billing quota.
export const STORAGE_CEILING_BYTES = 10 * 1024 ** 3;
export const NATIVE_HEADROOM_BYTES = 512 * 1024 ** 2;
const kinds = ["registry", "target"];
const bytes = value => Number.isSafeInteger(value) && value >= 0;

/** Reserve both eligible misses together; unknown occupancy or restore state must not permit a save. */
export function admitCoverageCache({ receipt, usage, restore }) {
  const usageBytes = usage?.active_caches_size_in_bytes;
  const candidates = Object.fromEntries(kinds.map(kind => {
    const size = receipt?.bytes?.[kind];
    const cap = receipt?.caps?.[kind + "Bytes"];
    return [kind, restore?.[kind] === "miss" && receipt?.eligible?.[kind] === true &&
      bytes(size) && bytes(cap) && size > 0 && size <= cap ? size : 0];
  }));
  const proposedBytes = candidates.registry + candidates.target;
  const limit = STORAGE_CEILING_BYTES - NATIVE_HEADROOM_BYTES;
  const available = bytes(usageBytes);
  const fits = available && Number.isSafeInteger(proposedBytes) && usageBytes <= limit && proposedBytes <= limit - usageBytes;
  const allowed = Object.fromEntries(kinds.map(kind => [kind, fits && candidates[kind] > 0]));
  return { schema: "akra.sonar-coverage-cache-admission/1",
    ceilingBytes: STORAGE_CEILING_BYTES, headroomBytes: NATIVE_HEADROOM_BYTES,
    usageBytes: available ? usageBytes : null, proposedBytes, candidates, allowed,
    reason: proposedBytes === 0 ? "no-eligible-miss" : !available ? "usage-unavailable" : fits ? "within-budget" : "shared-cache-budget" };
}

function main() {
  const [receiptPath, usagePath] = process.argv.slice(2);
  if (!receiptPath || !usagePath || !process.env.GITHUB_OUTPUT) throw new Error("usage: sonar-cache-admission.mjs <cache.json> <usage.json>");
  const receipt = JSON.parse(readFileSync(receiptPath, "utf8"));
  let usage = null;
  try { usage = JSON.parse(readFileSync(usagePath, "utf8")); } catch { /* fail closed */ }
  const restore = Object.fromEntries(kinds.map(kind => {
    const outcome = process.env[kind.toUpperCase() + "_RESTORE"];
    const hit = process.env[kind.toUpperCase() + "_HIT"];
    return [kind, outcome === "success" ? (hit === "true" ? "hit" : hit === "false" || hit === "" ? "miss" : "unknown") : "unknown"];
  }));
  const admission = admitCoverageCache({ receipt, usage, restore });
  receipt.saveAdmission = admission;
  writeFileSync(receiptPath, JSON.stringify(receipt, null, 2) + "\n");
  appendFileSync(process.env.GITHUB_OUTPUT, kinds.map(kind => kind + "-allowed=" + admission.allowed[kind]).join("\n") + "\n");
  console.log("Coverage cache save admission:", JSON.stringify(admission));
}
if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) main();
