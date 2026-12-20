import { readFile } from "node:fs/promises";
import { join } from "node:path";
import type { TunnelToolHost, TunnelToolHostsResult } from "../shared/tunnelMonitor";


const invalid = (): TunnelToolHostsResult => ({ status: "invalid", version: null, defaultToolHost: null, hosts: [] });
const missing = (): TunnelToolHostsResult => ({ status: "missing", version: null, defaultToolHost: null, hosts: [] });
const nonBlank = (value: unknown): value is string => typeof value === "string" && value.trim().length > 0;
// Gateway reads observationDirectory as Option<PathBuf>: only missing, null or a string parse.
const optionalPath = (value: unknown) => value === undefined || value === null || typeof value === "string";

/** Read-only summary for the Tunnel panel. It never launches or probes a remote host. */
export async function readChatgptToolHosts(akraHome: string): Promise<TunnelToolHostsResult> {
  let content: string;
  try { content = await readFile(join(akraHome, "chatgpt-shim", "tools.json"), "utf8"); }
  catch (error) { return (error as NodeJS.ErrnoException).code === "ENOENT" ? missing() : invalid(); }
  let raw: unknown;
  try { raw = JSON.parse(content); } catch { return invalid(); }
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return invalid();
  const value = raw as Record<string, unknown>;
  if (value.version === undefined) {
    const connector = value.connector;
    if (!connector || typeof connector !== "object" || Array.isArray(connector)) return invalid();
    const c = connector as Record<string, unknown>;
    if (!nonBlank(c.name) || !nonBlank(c.appId) || !optionalPath(value.observationDirectory)) return invalid();
    return { status: "ready", version: 1, defaultToolHost: "default", hosts: [{ id: "default", name: c.name, appId: c.appId, label: c.name, location: "local" }] };
  }
  if (value.version !== 2 || !Array.isArray(value.toolHosts)) return invalid();
  const ids = new Set<string>(), names = new Set<string>(), appIds = new Set<string>();
  const hosts: TunnelToolHost[] = [];
  for (const entry of value.toolHosts) {
    if (!entry || typeof entry !== "object" || Array.isArray(entry)) return invalid();
    const host = entry as Record<string, unknown>;
    if (!nonBlank(host.id) || !nonBlank(host.name) || !nonBlank(host.appId) || !nonBlank(host.label)
      || (host.location !== "local" && host.location !== "remote") || !optionalPath(host.observationDirectory)
      || ids.has(host.id) || names.has(host.name) || appIds.has(host.appId)
      || (host.location === "remote" && host.observationDirectory !== undefined && host.observationDirectory !== null)) return invalid();
    ids.add(host.id); names.add(host.name); appIds.add(host.appId);
    hosts.push({ id: host.id, name: host.name, appId: host.appId, label: host.label, location: host.location });
  }
  const defaultToolHost = value.defaultToolHost === undefined ? null : value.defaultToolHost;
  if (defaultToolHost !== null && (!nonBlank(defaultToolHost) || !ids.has(defaultToolHost))) return invalid();
  return { status: "ready", version: 2, defaultToolHost, hosts };
}
