import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdir, mkdtemp, readFile, readdir, rm, stat, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { afterEach, expect, test, vi } from "vitest";
import { ManagedTunnelBundle } from "../src/main/managedTunnelBundle";
import { copyVerifiedRelease } from "../src/main/verifiedReleaseDownload";

const roots: string[] = [];
const sourceCommit = "1".repeat(40);

afterEach(async () => {
  vi.unstubAllGlobals();
  vi.useRealTimers();
  await Promise.all(roots.splice(0).map(root => rm(root, { recursive: true, force: true })));
});

async function fixture() {
  const root = await mkdtemp(join(tmpdir(), "akra-tunnel-bundle-test-"));
  roots.push(root);
  const source = join(root, "source");
  const nodeEntry = process.platform === "win32" ? "manager/node/node.exe" : "manager/node/node";
  const managerEntry = "manager/dist/cli.js";
  const client = process.platform === "win32" ? "home/bin/tunnel-client.exe" : "home/bin/tunnel-client";
  for (const entry of [nodeEntry, managerEntry, client, "home/runtime/cokacremote/dist/src/stdio-server.js"]) {
    const file = join(source, entry);
    await mkdir(dirname(file), { recursive: true });
    await writeFile(file, "stub");
  }
  const manifest = { schemaVersion: 1, sourceCommit, platform: process.platform, architecture: process.arch, nodeEntry, managerEntry };
  await writeFile(join(source, "bundle.json"), JSON.stringify(manifest));
  const archive = join(root, "runtime.tar.gz");
  // Git Bash 의 GNU tar 는 `C:` 를 원격 호스트로 읽는다. 제품과 같은 Windows tar 를 쓴다.
  const tar = process.platform === "win32" ? join(process.env.SystemRoot ?? "C:\\Windows", "System32", "tar.exe") : "tar";
  execFileSync(tar, ["-czf", archive, "-C", source, "bundle.json", "manager", "home"]);
  const bytes = await readFile(archive);
  const receipt = { ...manifest, source: "runtime.tar.gz", bytes: bytes.length, sha256: createHash("sha256").update(bytes).digest("hex") };
  const receiptFile = join(root, "tunnel-runtime.json");
  const store = join(root, "releases");
  const bundle = new ManagedTunnelBundle(receiptFile, store);
  const writeReceipt = (value: typeof receipt) => writeFile(receiptFile, JSON.stringify(value));
  return { bundle, bytes, receipt, receiptFile, store, writeReceipt };
}

test("publishes the verified archive only once and reuses it across instances", async () => {
  const { bundle, receipt, receiptFile, store, writeReceipt } = await fixture();
  expect(await bundle.inspect()).toEqual({ state: "unavailable" });
  await writeReceipt(receipt);
  expect(await bundle.inspect()).toEqual({ state: "available" });
  const [one, two] = await Promise.all([bundle.install(), bundle.install()]);
  expect(one).toEqual(two);
  expect(await bundle.inspect()).toEqual({ state: "installed", bundle: one });
  expect(await new ManagedTunnelBundle(receiptFile, store).install()).toEqual(one);
  expect(await readdir(store)).toEqual([receipt.sha256]);
});

test("rejects mismatched archive bytes before publishing and accepts a matching HTTPS response", async () => {
  const { bundle, bytes, receipt, store, writeReceipt } = await fixture();
  await writeReceipt({ ...receipt, sha256: "2".repeat(64) });
  await expect(bundle.install()).rejects.toThrow("archive failed its integrity check");
  expect(await readdir(store)).toEqual([]);
  const source = "https://releases.example.test/tunnel/runtime.tar.gz";
  await writeReceipt({ ...receipt, source });
  const download = vi.fn()
    .mockResolvedValueOnce(new Response(null, { status: 302, headers: { location: "https://cdn.example.test/bundle" } }))
    .mockResolvedValueOnce(new Response(new Uint8Array(bytes)));
  vi.stubGlobal("fetch", download);
  await expect(bundle.install()).resolves.toMatchObject({ artifactHome: join(store, receipt.sha256, "home") });
  expect(download).toHaveBeenNthCalledWith(1, new URL(source), expect.objectContaining({ credentials: "omit" }));
  expect(download).toHaveBeenNthCalledWith(2, new URL("https://cdn.example.test/bundle"), expect.objectContaining({ credentials: "omit" }));
});

test("fails before contacting a redirect that downgrades from HTTPS", async () => {
  const { bundle, receipt, store, writeReceipt } = await fixture();
  await writeReceipt({ ...receipt, source: "https://releases.example.test/runtime.tar.gz" });
  const download = vi.fn(async () => new Response(null, { status: 302, headers: { location: "http://cdn.example.test/bundle" } }));
  vi.stubGlobal("fetch", download);
  await expect(bundle.install()).rejects.toThrow("Invalid Tunnel release source");
  expect(download).toHaveBeenCalledTimes(1);
  expect(await readdir(store)).toEqual([]);
});

test("a slow download continues while bytes arrive and stops when they do not", async () => {
  const root = await mkdtemp(join(tmpdir(), "akra-tunnel-bundle-test-"));
  roots.push(root);
  const chunks = ["one", "two", "three", "four"].map(text => Buffer.from(text));
  const bytes = Buffer.concat(chunks);
  const receipt = { source: "https://releases.example.test/runtime.tar.gz", bytes: bytes.length,
    sha256: createHash("sha256").update(bytes).digest("hex") };
  let body: ReadableStreamDefaultController<Uint8Array> | undefined;
  vi.stubGlobal("fetch", async () => new Response(new ReadableStream<Uint8Array>({ start(controller) { body = controller; } })));
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  const download = async (name: string) => {
    const output = join(root, name);
    body = undefined;
    const copy = copyVerifiedRelease(receipt, root, output);
    copy.catch(() => {});
    let sent = 0;
    const send = async (chunk: Buffer) => {
      while (!body) await new Promise(resolve => setImmediate(resolve));
      body!.enqueue(new Uint8Array(chunk));
      sent += chunk.length;
      while ((await stat(output).catch(() => ({ size: 0 }))).size < sent) await new Promise(resolve => setImmediate(resolve));
    };
    return { copy, output, send };
  };

  const slow = await download("slow");
  for (const chunk of chunks) {
    await slow.send(chunk);
    vi.advanceTimersByTime(60_000);
  }
  body!.close();
  await slow.copy;
  expect(await readFile(slow.output)).toEqual(bytes);

  const stalled = await download("stalled");
  await stalled.send(chunks[0]!);
  vi.advanceTimersByTime(90_000);
  await expect(stalled.copy).rejects.toThrow();
});
