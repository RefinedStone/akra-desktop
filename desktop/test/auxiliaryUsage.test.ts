import { describe, expect, it } from "vitest";
import { parseAuxiliaryUsage } from "../src/renderer/session/auxiliaryUsage";

const unknown = { knownTotal: null, knownCalls: 0 };
const empty = () => ({
  requests: 0, providerEntries: 0, settledProviderEntries: 0, outcomes: {},
  inputTokens: unknown, outputTokens: unknown, cachedTokens: unknown, latencyMs: { p50: null, p95: null },
});
const observed = () => ({
  requests: 3, providerEntries: 2, settledProviderEntries: 1, outcomes: { candidate: 1, busy: 1 },
  inputTokens: { knownTotal: 23, knownCalls: 1 }, outputTokens: { knownTotal: 0, knownCalls: 1 },
  cachedTokens: unknown, latencyMs: { p50: 15, p95: 15 },
});
const snapshot = () => ({ schemaVersion: 1, scope: "gatewayProcess", title: observed(), nextPrompt: empty() });

describe("auxiliary usage receipts", () => {
  it("preserves missing and measured zero independently and accepts in-flight entries", () => {
    const parsed = parseAuxiliaryUsage(snapshot());
    expect(parsed?.title.outputTokens).toEqual({ knownTotal: 0, knownCalls: 1 });
    expect(parsed?.title.cachedTokens).toEqual(unknown);
    expect(parsed?.nextPrompt.latencyMs).toEqual({ p50: null, p95: null });
    expect(parsed?.title.providerEntries).toBe(2);
    expect(parsed?.title.settledProviderEntries).toBe(1);
  });
  it("accepts partial lower-bound counters without inventing missing data in older gateways", () => {
    const base = snapshot();
    const inputTokens = {knownTotal:120,knownCalls:1,partialCalls:1};
    expect(parseAuxiliaryUsage({...base,title:{...base.title,inputTokens}})?.title.inputTokens).toEqual(inputTokens);
    expect(parseAuxiliaryUsage(base)?.title.inputTokens.partialCalls).toBeUndefined();
    for (const partialCalls of [-1,2,0.5,"1",null]) {
      expect(parseAuxiliaryUsage({...base,title:{...base.title,inputTokens:{...inputTokens,partialCalls}}})).toBeNull();
    }
  });
  it("does not assume an unsupported, invalid or contradictory receipt is zero", () => {
    const base = snapshot();
    for (const value of [
      undefined, null, {}, { ...base, schemaVersion: 2 }, { ...base, scope: "allTime" },
      { ...base, title: { ...base.title, providerEntries: 4 } },
      { ...base, title: { ...base.title, outcomes: { candidate: 4 } } },
      { ...base, title: { ...base.title, outcomes: { secret: 1 } } },
      { ...base, title: { ...base.title, inputTokens: { knownTotal: 0, knownCalls: 0 } } },
      { ...base, title: { ...base.title, latencyMs: { p50: 20, p95: 10 } } },
      { ...base, title: { ...base.title, outputTokens: { knownTotal: 3, knownCalls: 2 } } },
    ]) expect(parseAuxiliaryUsage(value)).toBeNull();
  });
  it("preserves rejection and skip outcomes and allows pending receipts", () => {
    const base = snapshot();
    const nextPrompt = { ...empty(), requests:8, providerEntries:4, settledProviderEntries:3,
      outcomes:{incomplete:1,refused:1,rateLimited:1,busy:1,budgetExhausted:1,alreadyAttempted:1,ineligible:1},
      latencyMs:{p50:10,p95:20} };
    expect(parseAuxiliaryUsage({...base,nextPrompt})?.nextPrompt.outcomes).toEqual(nextPrompt.outcomes);
  });
  it("accepts a request observed just before provider admission", () => {
    const base = snapshot();
    expect(parseAuxiliaryUsage({ ...base, nextPrompt: { ...empty(), requests: 1 } })).not.toBeNull();
  });
});
