import { readFileSync } from "node:fs";
import { expect, it, vi } from "vitest";
import { GatewayConnection } from "../src/main/gatewayConnection";
import { CONTEXT_RECIPIENTS, MODEL_STATES, PIECE_KINDS, PIECE_STATUSES, PROJECT_CHANGED, PROJECT_LIST_UNAVAILABLE, PROJECT_METHODS, READ_STATES, SOURCE_KINDS, TALK_PROVIDERS, TALK_SPEAKERS, type ContextStatus, type ListContextResult, type ReadProgress } from "../src/shared/projectContext";
import { BASIC_RECORDING, startFakeGateway, uniqueTestEndpoint } from "./fake-gateway/fakeGateway";
import { contractTypeErrors } from "./fixtures/contractTypes";

const contract = JSON.parse(readFileSync(new URL("../../tests/fixtures/project_context_contract_v1.json", import.meta.url), "utf8"));
const types: Record<keyof typeof PROJECT_METHODS, readonly [string, string]> = {
  status: ["EmptyContext", "ContextStatus"], configure: ["ConfigureParams", "ContextStatus"],
  setReading: ["SetReadingParams", "ContextStatus"], setClaude: ["SetClaudeParams", "ContextStatus"], lends: ["LendsParams", "LendResult"],
  list: ["EmptyContext", "ListContextResult"], find: ["FindContextParams", "FindContextResult"],
  lend: ["LendParams", "LendResult"], putPiece: ["PutPieceParams", "Piece"],
  editPiece: ["EditPieceParams", "Piece"], pinPiece: ["PinPieceParams", "Piece"],
  deletePiece: ["DeletePieceParams", "EmptyContext"], lock: ["LockProjectParams", "Project"],
  forget: ["ForgetProjectParams", "ForgottenProject"], clearIndex: ["ClearIndexParams", "ContextStatus"],
  model: ["ModelParams", "ModelStatus"],
};

it("types the same request/response JSON as Rust and rejects unknown fields and enum values", () => {
  let number = 0;
  const typed = (type: string, value: unknown) => `const sample${number++}: ${type} = ${JSON.stringify(value)};`;
  const bad = (type: string, value: unknown) => "// @ts-expect-error\n" + typed(type, value);
  const lines: string[] = [];
  for (const [name, [paramsType, resultType]] of Object.entries(types)) {
    const sample = contract.methods[name];
    lines.push(typed(paramsType, sample.params), typed(resultType, sample.result));
    lines.push(bad(paramsType, { ...sample.params, unknown: null }), bad(resultType, { ...sample.result, unknown: null }));
  }
  lines.push(typed("ProjectChanged", contract.changed.params), bad("ProjectChanged", {}));
  lines.push(typed("IndexedTalk", contract.indexedTalk), typed("TalkCheckpoint", contract.checkpoint));
  for (const progress of Object.values(contract.progressByPhase)) lines.push(typed("ReadProgress", progress));
  for (const author of contract.authors) lines.push(typed("PieceAuthor", author));
  for (const snapshot of contract.readPiecesByStatus) lines.push(typed("ReadPiece", snapshot));
  for (const listed of contract.listedPiecesByStatus) lines.push(typed("ListedPiece", listed));
  for (const recipient of CONTEXT_RECIPIENTS) lines.push(typed("LendParams", { ...contract.methods.lend.params, recipient }));
  for (const provider of TALK_PROVIDERS) lines.push(typed("IndexedTalk", { ...contract.indexedTalk, provider }));
  for (const speaker of TALK_SPEAKERS) lines.push(typed("IndexedTalk", { ...contract.indexedTalk, speaker }));
  for (const kind of PIECE_KINDS) lines.push(typed("Piece", { ...contract.methods.putPiece.result, kind }));
  for (const sourceKind of SOURCE_KINDS) lines.push(typed("Piece", { ...contract.methods.putPiece.result, sourceKind }));
  lines.push(
    bad("Piece", { ...contract.methods.putPiece.result, kind: "unknown" }),
    bad("Piece", { ...contract.methods.putPiece.result, sourceKind: "unknown" }),
    bad("Piece", { ...contract.methods.putPiece.result, author: { kind: "person", unknown: null } }),
    bad("LendParams", { ...contract.methods.lend.params, recipient: "unknown" }),
    bad("IndexedTalk", { ...contract.indexedTalk, speaker: "tool" }),
    bad("ReadPiece", { ...contract.readPiecesByStatus[0], status: "unknown" }),
    bad("PieceAuthor", { kind: "bot" }),
    bad("ListedPiece", { ...contract.listedPiecesByStatus[0], status: "unknown" }),
    bad("ContextStatus", { ...contract.methods.status.result, enabled: "yes" }),
    bad("ReadProgress", { ...contract.progressByPhase.done, state: "unknown" }),
    bad("ModelStatus", { ...contract.methods.model.result, state: "unknown" }),
  );
  expect(contractTypeErrors("projectContext", lines)).toBe("");
});

it("names every method, closed value and OFF response from the common fixture", () => {
  expect(Object.fromEntries(Object.entries(contract.methods).map(([name, value]) => [name, (value as { method: string }).method]))).toEqual(PROJECT_METHODS);
  expect(contract.changed.method).toBe(PROJECT_CHANGED);
  expect(contract.listUnavailable.error).toEqual({ code: -32000, message: PROJECT_LIST_UNAVAILABLE });
  expect(contract.values).toEqual({ pieceKind: PIECE_KINDS, pieceStatus: PIECE_STATUSES, sourceKind: SOURCE_KINDS, recipient: CONTEXT_RECIPIENTS, provider: TALK_PROVIDERS, speaker: TALK_SPEAKERS, readState: READ_STATES, modelState: MODEL_STATES });
  expect(contract.methods.status.result).toEqual({ enabled: false, progress: { state: "reading", readTalks: 0, failedTalks: 0, totalTalks: 0 }, claudeTalks: false });
});

async function withGateway(projectContext: boolean | ContextStatus, run: (request: (method: string, params?: object) => Promise<Record<string, unknown>>) => Promise<void>, host?: string) {
  const gateway = await startFakeGateway(uniqueTestEndpoint(), BASIC_RECORDING, { projectContext, hosts: ["fixture-remote"] });
  const replies = new Map<number, Record<string, unknown>>();
  let online = false;
  let id = 0;
  const connection = new GatewayConnection({
    endpoint: gateway.endpoint,
    ...(host ? { host } : {}),
    onState: state => { online = state.phase === "connected"; },
    onMessage: text => { const message = JSON.parse(text); if (typeof message.id === "number") replies.set(message.id, message); },
  });
  connection.start();
  try {
    await vi.waitFor(() => expect(online).toBe(true));
    await run(async (method, params = {}) => {
      const requestId = ++id;
      expect(connection.send(JSON.stringify({ jsonrpc: "2.0", id: requestId, method, params }))).toBe(true);
      await vi.waitFor(() => expect(replies.has(requestId)).toBe(true));
      return replies.get(requestId)!;
    });
    expect(gateway.receivedMethods).not.toContain("turn/start");
  } finally {
    connection.close();
    await gateway.close();
  }
}

it("serves OFF status and configure through the real Desktop transport, then replays every fixture", async () => {
  await withGateway(true, async request => {
    expect((await request(PROJECT_METHODS.status)).result).toEqual(contract.methods.status.result);
    for (const method of Object.values(PROJECT_METHODS).filter(method => !contract.disabled.allowedMethods.includes(method))) {
      expect((await request(method)).error).toEqual(contract.disabled.error);
    }
    expect((await request(PROJECT_METHODS.list)).result).toEqual({ ...contract.methods.list.result, pieces: [] });
    expect((await request(PROJECT_METHODS.configure, contract.methods.configure.params)).result).toEqual(contract.methods.configure.result);
    for (const [name, sample] of Object.entries(contract.methods) as Array<[string, { method: string; params: object; result: unknown }]>) {
      if (name === "status" || name === "configure") continue;
      expect((await request(sample.method, sample.params)).result).toEqual(sample.result);
    }
    await request(PROJECT_METHODS.configure, { enabled: false, lockedProjects: [] });
    expect((await request(PROJECT_METHODS.find, contract.methods.find.params)).error).toEqual(contract.disabled.error);
  });
});

it("only adds locks when turned on, and changes nothing for an unknown project", async () => {
  await withGateway(true, async request => {
    const known = contract.methods.list.result.projects[0].project.id;
    const turnOn = (lockedProjects: string[]) => request(PROJECT_METHODS.configure, { enabled: true, lockedProjects });
    const locked = async () => ((await request(PROJECT_METHODS.list)).result as ListContextResult).projects.map(entry => entry.project.locked);
    expect((await turnOn([known, "p-unknown"])).error).toEqual(contract.stale.error);
    expect((await request(PROJECT_METHODS.status)).result).toEqual(contract.methods.status.result);
    expect(await locked()).toEqual([false]);
    await turnOn([known]);
    await turnOn([]);
    expect(await locked()).toEqual([true]);
    await request(PROJECT_METHODS.lock, { projectId: known, locked: false, expectedGeneration: 0 });
    expect(await locked()).toEqual([false]);
  });
});

it("changes the reading state only on a reading request or a clear, from every phase", async () => {
  const phases: Record<string, ReadProgress> = { first: contract.methods.status.result.progress, ...contract.progressByPhase };
  for (const progress of Object.values(phases)) {
    await withGateway({ enabled: true, progress }, async request => {
      const restart = async () => {
        for (const enabled of [false, true]) await request(PROJECT_METHODS.configure, { enabled, lockedProjects: [] });
        return (await request(PROJECT_METHODS.status)).result;
      };
      expect(await restart()).toEqual({ enabled: true, progress });
      for (const [reading, state] of [[true, "reading"], [false, "stopped"]] as const) {
        await request(PROJECT_METHODS.setReading, { reading });
        expect(await restart()).toEqual({ enabled: true, progress: { ...progress, state } });
      }
      await request(PROJECT_METHODS.clearIndex, { projectId: null });
      expect(await restart()).toEqual({ enabled: true, progress: { state: "stopped", readTalks: 0, failedTalks: 0, totalTalks: progress.totalTalks } });
    });
  }
});

it("distinguishes absent and remote support from disabled support", async () => {
  for (const [present, host] of [[false, undefined], [true, "fixture-remote"]] as const) {
    await withGateway(present, async request => {
      expect((await request(PROJECT_METHODS.status)).error).toMatchObject({ code: -32601 });
      expect((await request(PROJECT_METHODS.configure, contract.methods.configure.params)).error).toMatchObject({ code: -32601 });
    }, host);
  }
});
