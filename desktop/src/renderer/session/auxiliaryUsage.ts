// Only aggregate usage from the current local Gateway process. Do not infer billed cost.
export interface TokenObservation {
  knownTotal: number | null;
  knownCalls: number;
  /** Known lower-bound samples whose request did not settle completely. */
  partialCalls?: number;
}
export interface AuxiliaryKindUsage {
  requests: number;
  providerEntries: number;
  settledProviderEntries: number;
  outcomes: Record<string, number>;
  inputTokens: TokenObservation;
  outputTokens: TokenObservation;
  cachedTokens: TokenObservation;
  latencyMs: { p50: number | null; p95: number | null };
}
export interface AuxiliaryUsageSnapshot {
  schemaVersion: 1;
  scope: "gatewayProcess";
  title: AuxiliaryKindUsage;
  nextPrompt: AuxiliaryKindUsage;
}
const OUTCOMES = ["candidate", "noCandidate", "invalidOutput", "unavailable", "timeout", "incomplete", "refused", "providerError", "rateLimited", "cancelled", "ineligible", "unsupported", "busy", "alreadyAttempted", "budgetExhausted"] as const;
const record = (value: unknown): Record<string, unknown> | null =>
  value !== null && typeof value === "object" && !Array.isArray(value) ? value as Record<string, unknown> : null;
const integer = (value: unknown): value is number => typeof value === "number" && Number.isSafeInteger(value) && value >= 0;
const nullableInteger = (value: unknown): value is number | null => value === null || integer(value);

function token(value: unknown, settled: number): TokenObservation | null {
  const row = record(value);
  if (!row || !nullableInteger(row.knownTotal) || !integer(row.knownCalls)
      || row.knownCalls > settled || (row.knownCalls === 0) !== (row.knownTotal === null)) return null;
  const partial = row.partialCalls;
  if (partial !== undefined && (!integer(partial) || partial > row.knownCalls)) return null;
  return { knownTotal: row.knownTotal, knownCalls: row.knownCalls,
    ...(partial !== undefined ? { partialCalls: partial } : {}) };
}

function kind(value: unknown): AuxiliaryKindUsage | null {
  const row = record(value);
  if (!row || !integer(row.requests) || !integer(row.providerEntries) || !integer(row.settledProviderEntries)
      || row.providerEntries > row.requests || row.settledProviderEntries > row.providerEntries) return null;
  const input = token(row.inputTokens, row.settledProviderEntries);
  const output = token(row.outputTokens, row.settledProviderEntries);
  const cached = token(row.cachedTokens, row.settledProviderEntries);
  const latency = record(row.latencyMs), counts = record(row.outcomes);
  if (!input || !output || !cached || !latency || !counts
      || !nullableInteger(latency.p50) || !nullableInteger(latency.p95)
      || (latency.p50 === null) !== (row.settledProviderEntries === 0)
      || (latency.p95 === null) !== (row.settledProviderEntries === 0)
      || (latency.p50 !== null && latency.p95 !== null && latency.p50 > latency.p95)) return null;
  const outcomes: Record<string, number> = {};
  let total = 0;
  for (const key of OUTCOMES) {
    if (!Object.hasOwn(counts, key)) continue;
    const count = counts[key];
    if (!integer(count)) return null;
    outcomes[key] = count;
    total += count;
  }
  // No unknown counters, no fabricated zero usage and no impossible completion counts.
  if (Object.keys(counts).length !== Object.keys(outcomes).length || !Number.isSafeInteger(total)
      || total < row.settledProviderEntries || total + row.providerEntries - row.settledProviderEntries > row.requests) return null;
  return { requests: row.requests, providerEntries: row.providerEntries, settledProviderEntries: row.settledProviderEntries,
    outcomes, inputTokens: input, outputTokens: output, cachedTokens: cached, latencyMs: { p50: latency.p50, p95: latency.p95 } };
}

export function parseAuxiliaryUsage(value: unknown): AuxiliaryUsageSnapshot | null {
  const row = record(value);
  if (!row || row.schemaVersion !== 1 || row.scope !== "gatewayProcess") return null;
  const title = kind(row.title), nextPrompt = kind(row.nextPrompt);
  return title && nextPrompt ? { schemaVersion: 1, scope: "gatewayProcess", title, nextPrompt } : null;
}
