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

// Estimate a repeat of a measured two-entry miss without reserving or writing a cache.
function previewCoverageCache({ receipt, usage }) {
  if (receipt?.schema !== "akra.sonar-coverage-cache/1" ||
      !/^[0-9a-f]{40}$/.test(receipt.sourceSha ?? "") ||
      !/^[0-9a-f]{64}$/.test(receipt.contractDigest ?? "") ||
      !/^[1-9][0-9]*$/.test(receipt.runId ?? "") || !/^[1-9][0-9]*$/.test(receipt.attempt ?? "") ||
      receipt.seal !== "success" || receipt.workspacePrune !== "success" ||
      receipt.instrument?.exitCode !== 0 || receipt.instrument.commit !== receipt.sourceSha ||
      receipt.instrument.runId !== receipt.runId || receipt.instrument.attempt !== receipt.attempt ||
      receipt.bytes?.kind !== "regular-file-length" ||
      !kinds.every(kind => receipt.restore?.[kind] === "miss")) {
    throw new Error("preflight requires a successful sealed Rust coverage receipt with both cache misses");
  }
  const admission = admitCoverageCache({ receipt, usage, restore: receipt.restore });
  if (!kinds.every(kind => admission.candidates[kind] > 0)) {
    throw new Error("preflight requires both missed entries to be eligible and within their measured caps");
  }
  const maxUsageBytes = admission.ceilingBytes - admission.headroomBytes - admission.proposedBytes;
  const status = admission.usageBytes === null ? "usage-unavailable" :
    kinds.every(kind => admission.allowed[kind]) ? "fits-snapshot" : "blocked";
  return { schema: "akra.sonar-coverage-cache-preflight/1", status,
    measured: { sourceSha: receipt.sourceSha, runId: receipt.runId, attempt: receipt.attempt,
      contractDigest: receipt.contractDigest },
    currentUsageBytes: admission.usageBytes, estimatedEntryBytes: admission.proposedBytes, maxUsageBytes,
    additionalFreeBytes: admission.usageBytes === null ? null : Math.max(0, admission.usageBytes - maxUsageBytes) };
}

function preflight(receiptPath, usagePath) {
  if (!receiptPath || !usagePath) throw new Error(
    "usage: sonar-cache-admission.mjs --preflight <cache.json> <live-repository-usage.json>");
  const receipt = JSON.parse(readFileSync(receiptPath, "utf8"));
  let usage = null;
  try { usage = JSON.parse(readFileSync(usagePath, "utf8")); } catch { /* unknown, never fits */ }
  const result = previewCoverageCache({ receipt, usage });
  console.log(JSON.stringify(result, null, 2));
  if (result.status !== "fits-snapshot") process.exitCode = 2;
}

function main() {
  const [receiptPath, usagePath, preflightUsagePath] = process.argv.slice(2);
  if (receiptPath === "--preflight") return preflight(usagePath, preflightUsagePath);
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
