import { readFileSync } from "node:fs";
import type { ContextStatus, ListContextResult } from "../../src/shared/projectContext.ts";
import { PROJECT_METHODS } from "../../src/shared/projectContext.ts";
import type { FakeKernelReply } from "./fakeGateway";

const fixture = JSON.parse(readFileSync(new URL("../../../tests/fixtures/project_context_contract_v1.json", import.meta.url), "utf8"));
/** Each fake Gateway owns isolated status; never reads a user project or settings file. */
export function projectContextReplies(first: ContextStatus = fixture.methods.status.result): (method: string, params: Record<string, unknown>) => FakeKernelReply {
  let status = structuredClone(first);
  const samples = new Map<string, { result: unknown }>(Object.values(fixture.methods as Record<string, { method: string; result: unknown }>).map(sample => [sample.method, sample]));
  return (method, params) => {
    const sample = samples.get(method);
    if (!sample) return { error: { code: -32601, message: "project fixture unsupported" } };
    if (method === PROJECT_METHODS.status) return { result: structuredClone(status) };
    if (method === PROJECT_METHODS.configure) {
      if (typeof params.enabled !== "boolean" || !Array.isArray(params.lockedProjects)) {
        return { error: { code: -32602, message: "invalid fixture configuration" } };
      }
      const known = (fixture.methods.list.result as ListContextResult).projects.map(listed => listed.project.id);
      if (!params.lockedProjects.every(id => known.includes(id))) return { error: structuredClone(fixture.stale.error) };
      status = { ...status, enabled: params.enabled };
      return { result: structuredClone(status) };
    }
    if (method === PROJECT_METHODS.list && !status.enabled) return { result: { ...structuredClone(fixture.methods.list.result), pieces: [] } };
    if (!status.enabled) return { error: structuredClone(fixture.disabled.error) };
    if (method === PROJECT_METHODS.setReading) {
      if (typeof params.reading !== "boolean") return { error: { code: -32602, message: "invalid fixture reading" } };
      status = { ...status, progress: { ...status.progress, state: params.reading ? "reading" : "stopped" } };
      return { result: structuredClone(status) };
    }
    if (method === PROJECT_METHODS.clearIndex) {
      status = { ...status, progress: { state: "stopped", readTalks: 0, failedTalks: 0, totalTalks: status.progress.totalTalks } };
      return { result: structuredClone(status) };
    }
    return { result: structuredClone(sample.result) };
  };
}
