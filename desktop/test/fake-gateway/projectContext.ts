import { readFileSync } from "node:fs";
import type { ContextStatus } from "../../src/shared/projectContext.ts";
import { PROJECT_METHODS } from "../../src/shared/projectContext.ts";
import type { FakeKernelReply } from "./fakeGateway";

const fixture = JSON.parse(readFileSync(new URL("../../../tests/fixtures/project_context_contract_v1.json", import.meta.url), "utf8"));
/** Each fake Gateway owns isolated status; never reads a user project or settings file. */
export function projectContextReplies(): (method: string, params: Record<string, unknown>) => FakeKernelReply {
  let status: ContextStatus = structuredClone(fixture.methods.status.result);
  const samples = new Map<string, { result: unknown }>(Object.values(fixture.methods as Record<string, { method: string; result: unknown }>).map(sample => [sample.method, sample]));
  return (method, params) => {
    const sample = samples.get(method);
    if (!sample) return { error: { code: -32601, message: "project fixture unsupported" } };
    if (method === PROJECT_METHODS.status) return { result: structuredClone(status) };
    if (method === PROJECT_METHODS.configure) {
      if (typeof params.enabled !== "boolean" || !Array.isArray(params.lockedProjects)) {
        return { error: { code: -32602, message: "invalid fixture configuration" } };
      }
      status = structuredClone(params.enabled ? fixture.methods.configure.result : fixture.methods.status.result);
      return { result: structuredClone(status) };
    }
    if (!status.enabled) return { error: structuredClone(fixture.disabled.error) };
    return { result: structuredClone(sample.result) };
  };
}
