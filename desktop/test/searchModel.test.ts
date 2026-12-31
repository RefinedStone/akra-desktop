import { createHash } from "node:crypto";
import { mkdir, mkdtemp, readdir, readFile, rm, utimes, writeFile } from "node:fs/promises";
import { createServer, type Server, type ServerResponse } from "node:http";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, beforeEach, expect, test, vi } from "vitest";

import { SearchModel, type SearchModelRelease } from "../src/main/searchModel";
import type { SearchModelState } from "../src/shared/bridge";

const weights = Buffer.alloc(300_000, "가짜 모델"), words = Buffer.from(JSON.stringify({ 달여울: 1 }));
const pinned = (name: string, body: Buffer) => ({ name, source: `https://models.example.test/${name}`, bytes: body.length, sha256: createHash("sha256").update(body).digest("hex") });
const RELEASE: SearchModelRelease = { commit: "a".repeat(40), files: [pinned("model.onnx", weights), pinned("tokenizer.json", words)], spare: 0 };

let root: string, server: Server, asked: string[], reply: (name: string, response: ServerResponse) => void;
const send = (name: string, response: ServerResponse) => { response.end(name === "model.onnx" ? weights : words); };

beforeEach(async () => {
  root = join(await mkdtemp(join(tmpdir(), "akra-search-model-")), "search-model");
  asked = [];
  reply = send;
  server = createServer((request, response) => { asked.push(request.url!); reply(request.url!.slice(1), response); });
  await new Promise<void>((done) => server.listen(0, "127.0.0.1", done));
  const real = fetch, { port } = server.address() as AddressInfo;
  // 제품은 https 만 받는다. 시험은 그 주소를 이 컴퓨터의 가짜 서버로 돌린다.
  vi.stubGlobal("fetch", (url: URL, options: RequestInit) => real(`http://127.0.0.1:${port}${url.pathname}`, options));
});
afterEach(async () => {
  vi.unstubAllGlobals();
  server.closeAllConnections();
  await new Promise((done) => server.close(done));
  await rm(join(root, ".."), { recursive: true, force: true });
});

const open = (release = RELEASE) => {
  const seen: SearchModelState[] = [];
  return { seen, model: new SearchModel(root, (state) => seen.push(state), release) };
};
const left = () => readdir(root).catch(() => []);

test("a checked model appears at once under its commit, and is downloaded only once", async () => {
  const { model, seen } = open();
  expect(await model.get()).toMatchObject({ state: "absent", total: weights.length + words.length, failure: null });
  expect(await left()).toEqual([]);
  await Promise.all([model.download(), model.download()]);
  expect(asked).toEqual(["/model.onnx", "/tokenizer.json"]);
  expect(await left()).toEqual([RELEASE.commit]);
  expect(await readFile(join(root, RELEASE.commit, "model.onnx"))).toEqual(weights);
  expect(await readFile(join(root, RELEASE.commit, "tokenizer.json"))).toEqual(words);
  const received = seen.filter(({ state }) => state === "downloading").map((each) => each.received);
  expect(received.length).toBeGreaterThan(1);
  expect(received).toEqual([...received].sort((a, b) => a - b));
  expect(seen.at(-1)).toMatchObject({ state: "ready", failure: null });
  await model.download();
  expect(asked).toHaveLength(2);
});

test.each([
  ["different bytes of the same size", "mismatch", (name: string, response: ServerResponse) => response.end(name === "model.onnx" ? Buffer.alloc(weights.length, "x") : words)],
  ["a longer file", "mismatch", (_name: string, response: ServerResponse) => response.end(Buffer.concat([weights, words]))],
  ["a broken second file", "mismatch", (name: string, response: ServerResponse) => response.end(name === "model.onnx" ? weights : "x")],
  ["an error page", "network", (_name: string, response: ServerResponse) => { response.statusCode = 503; response.end("busy"); }],
  ["a lost connection", "network", (_name: string, response: ServerResponse) => {
    response.setHeader("content-length", weights.length);
    response.write(weights.subarray(0, 100_000), () => response.destroy());
  }],
] as const)("%s leaves nothing behind and can be tried again", async (_what, failure, broken) => {
  const { model } = open();
  reply = broken;
  await model.download();
  expect(await model.get()).toMatchObject({ state: "absent", received: 0, failure });
  expect(await left()).toEqual([]);
  reply = send;
  await model.download();
  expect(await model.get()).toMatchObject({ state: "ready", failure: null });
});

test("a full disk is found before anything is asked, and an unusable folder is not a network failure", async () => {
  const { model } = open({ ...RELEASE, spare: Number.MAX_SAFE_INTEGER / 2 });
  await model.download();
  expect(await model.get()).toMatchObject({ state: "absent", failure: "space" });
  await rm(root, { recursive: true });
  await writeFile(root, "폴더가 아니다");
  const { model: blocked } = open();
  await blocked.download();
  expect((await blocked.get()).failure).toBe("files");
  expect(asked).toEqual([]);
});

test("stopping deletes what was received and is not a failure", async () => {
  const { model } = open();
  let hanging: ServerResponse | undefined;
  reply = (_name, response) => { hanging = response; response.setHeader("content-length", weights.length); response.write(weights.subarray(0, 100_000)); };
  const done = model.download();
  await vi.waitFor(async () => expect((await model.get()).received).toBeGreaterThan(0));
  model.stop();
  await done;
  expect(hanging).toBeDefined();
  expect(await model.get()).toMatchObject({ state: "absent", received: 0, failure: null });
  expect(await left()).toEqual([]);
});

test("a model is deleted only after the person chose it, and a restart remembers the choice", async () => {
  const { model } = open();
  await model.download();
  await model.remove();
  expect((await model.get()).state).toBe("ready");
  await model.discard();
  expect((await model.get()).state).toBe("removing");
  expect((await left()).sort()).toEqual([RELEASE.commit, "removing"].sort());
  const { model: restarted, seen } = open();
  expect((await restarted.get()).state).toBe("removing");
  await restarted.download();
  expect(asked).toHaveLength(2);
  await restarted.remove();
  expect(seen.at(-1)).toMatchObject({ state: "absent", failure: null });
  expect(await left()).toEqual([]);
  // 폴더를 지운 뒤 표시를 지우기 전에 끝났다. 새로 받은 것은 지우지 않는다.
  await writeFile(join(root, "removing"), "");
  await restarted.download();
  expect((await restarted.get()).state).toBe("ready");
});

test("only old leftovers of a crash are deleted at the start", async () => {
  const { model } = open();
  for (const name of [".stage-old", ".stage-new", "other"]) await mkdir(join(root, name), { recursive: true });
  await utimes(join(root, ".stage-old"), new Date(0), new Date(0));
  await utimes(join(root, "other"), new Date(0), new Date(0));
  await model.clean();
  expect((await left()).sort()).toEqual([".stage-new", "other"]);
});
