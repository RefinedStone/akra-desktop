import { mkdtemp, mkdir, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, expect, test } from "vitest";
import { readChatgptToolHosts } from "../src/main/chatgptToolHosts";

const homes: string[] = [];
async function home() { const value = await mkdtemp(join(tmpdir(), "akra-tool-hosts-")); homes.push(value); await mkdir(join(value, "chatgpt-shim")); return value; }
afterEach(async () => { await Promise.all(homes.splice(0).map(value => rm(value, { recursive: true, force: true }))); });
async function save(root: string, value: unknown) { await writeFile(join(root, "chatgpt-shim", "tools.json"), JSON.stringify(value)); }

test("missing tools.json is reported without inventing a local host", async () => {
  const root = await home();
  expect(await readChatgptToolHosts(root)).toEqual({ status: "missing", version: null, defaultToolHost: null, hosts: [] });
});

test("legacy v1 connector is represented as one local default host", async () => {
  const root = await home(); await save(root, { connector: { name: "tunnel-win", appId: "app-win" }, observationDirectory: "C:/audit" });
  expect(await readChatgptToolHosts(root)).toEqual({ status: "ready", version: 1, defaultToolHost: "default", hosts: [{ id: "default", name: "tunnel-win", appId: "app-win", label: "tunnel-win", location: "local" }] });
});

test("v2 hosts show their location and configured default without probing remote hosts", async () => {
  const root = await home(); await save(root, { version: 2, defaultToolHost: "mac", toolHosts: [
    { id: "win", name: "tunnel-win", appId: "app-win", label: "Windows", location: "local", observationDirectory: "C:/audit" },
    { id: "mac", name: "tunnel-mac", appId: "app-mac", label: "Mac", location: "remote" },
  ] });
  const result = await readChatgptToolHosts(root);
  expect(result).toMatchObject({ status: "ready", version: 2, defaultToolHost: "mac", hosts: [{ id: "win", location: "local" }, { id: "mac", location: "remote" }] });
});

test("invalid version, duplicate identity, unknown default and remote observation path fail closed", async () => {
  const root = await home();
  for (const value of [
    { version: 3, toolHosts: [] },
    { version: 2, toolHosts: [{ id: "x", name: "a", appId: "1", label: "A", location: "local" }, { id: "x", name: "b", appId: "2", label: "B", location: "remote" }] },
    { version: 2, defaultToolHost: "missing", toolHosts: [{ id: "x", name: "a", appId: "1", label: "A", location: "local" }] },
    { version: 2, toolHosts: [{ id: "x", name: "a", appId: "1", label: "A", location: "remote", observationDirectory: "/audit" }] },
    { version: 2, toolHosts: [{ id: "x", name: "a", appId: "1", label: "A", location: "local", observationDirectory: 7 }] },
    { connector: { name: "a", appId: "1" }, observationDirectory: { path: "/audit" } },
  ]) { await save(root, value); expect(await readChatgptToolHosts(root)).toEqual({ status: "invalid", version: null, defaultToolHost: null, hosts: [] }); }
});

test("malformed JSON is reported as invalid without exposing file contents", async () => {
  const root = await home(); await writeFile(join(root, "chatgpt-shim", "tools.json"), "{not-json}");
  expect(await readChatgptToolHosts(root)).toEqual({ status: "invalid", version: null, defaultToolHost: null, hosts: [] });
});
