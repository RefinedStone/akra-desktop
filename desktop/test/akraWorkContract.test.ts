import { contractTypeErrors } from "./fixtures/contractTypes";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { expect, it } from "vitest";

import { akraMessageIds } from "../src/renderer/views/dotSend";
import { AKRA_WORK_CHANGED, AKRA_WORK_METHODS, ATTEMPT_STATES, BOT_ROLES, CHUNK_STATES, ENGINES, LISTENING, ROW_MARKS, WORK_STAGES, type EnginesResult, type ReadResult } from "../src/shared/akraWork";

const desktop = fileURLToPath(new URL("../", import.meta.url));
/** Rust 의 `akra_work_host_port.rs` 시험이 같은 파일을 읽는다. */
const contract = JSON.parse(readFileSync(resolve(desktop, "../tests/fixtures/akra_work_contract_v1.json"), "utf8"));
const { methods } = contract;
const reads = methods.read.results as Record<string, ReadResult>;
const works = Object.values(reads).flatMap((result) => result.works);

/** 본보기를 글자 그대로 타입에 넣는다. 그래서 틀린 값, 빠진 칸, 모르는 칸을 tsc 가 거절한다. */
const typeErrors = (lines: readonly string[]) => contractTypeErrors("akraWork", lines);

let count = 0;
const typed = (type: string, value: unknown) => `const sample${count++}: ${type} = ${JSON.stringify(value)};`;
const refused = (type: string, value: unknown) => `// @ts-expect-error\n${typed(type, value)}`;

it("builds a pick from the original question without looking up the project again", () => {
  const read: ReadResult = contract.manyProjects.read;
  const part = read.parts![1]!;
  const project = part.candidates![0]!.project;
  expect(read.projects!.some((p) => p.id === project.id)).toBe(false);
  expect({ partId: part.id, version: part.version, project, previous: null }).toEqual(contract.manyProjects.pick.assignment);
});

it("matches a masked workspace by the original journal fingerprint only", () => {
  const read: ReadResult = contract.manyProjects.read;
  const line = read.said[0]!;
  const fingerprint = (workspace: string | null) => createHash("sha256").update(JSON.stringify([line.text, workspace])).digest("hex");
  expect(line.workspace).toBeNull();
  expect(read.deliveryProofs?.[line.number]).toBe(fingerprint("/sample/달빛"));
  expect(read.deliveryProofs?.[line.number]).not.toBe(fingerprint("/sample/blue"));
  expect(read.deliveryProofs?.[line.number]).not.toBe(fingerprint(null));
  expect(reads.feature!.deliveryProofs).toBeUndefined();
});

it("types every sample that the screen sends and reads", () => {
  expect(typeErrors([
    typed("ReadResult", contract.manyProjects.read),
    typed("AssignmentParams", contract.manyProjects.pick), typed("AssignmentParams", contract.manyProjects.correct),
    typed("Said", contract.projectContext.said), typed("Decision", contract.projectContext.decision),
    typed("SayParams", contract.projectContext.say), typed("Said", contract.projectContext.picked),
    typed("WorkView", { ...reads.deciding!.works[0], bots: contract.projectContext.bots, pastProjects: contract.projectContext.pastProjects }),
    typed("SayParams", methods.say.params), typed("SayResult", methods.say.result),
    typed("StopParams", methods.stop.params), typed("StopResult", methods.stop.result),
    typed("AnswerParams", methods.answer.params), typed("SayResult", methods.answer.result),
    typed("ReadParams", methods.read.params), ...Object.values(reads).map((result) => typed("ReadResult", result)),
    typed("ReadResult", { said: [], works: [] }),
    ...LISTENING.map((listening) => typed("ReadResult", { ...reads.question, listening })),
    typed("ReadResult", { ...reads.question, listening: "failed", oldCodex: "0.144.0" }),
    typed("WorkView", { ...reads.deciding!.works[0], notStarted: true }),
    typed("EnginesResult", methods.readEngines.result),
    typed("EngineSettings", methods.updateEngines.params), typed("EnginesResult", methods.updateEngines.result),
    typed("UpdateEnginesParams", { ...methods.updateEngines.params, expected: methods.readEngines.result.settings }),
  ])).toBe("");
});

it("refuses a wrong scalar, a missing or unknown field, an unknown value and a part of another kind", () => {
  const work = reads.feature!.works[0]!.work;
  const { goal: _goal, ...noGoal } = work;
  expect(typeErrors([
    refused("SayResult", { number: "1" }),
    refused("ProjectView", { ...contract.manyProjects.read.projects[0], reason: "unknown" }),
    refused("SpeechPart", { ...contract.manyProjects.read.parts[0], state: "unknown" }),
    refused("AssignPart", { ...contract.manyProjects.correct.assignment, previous: { workId: "w" } }),
    refused("SayParams", { ...contract.projectContext.say, projectId: null }),
    refused("SayParams", { ...contract.projectContext.say, questionNumber: "2" }),
    refused("WorkView", { ...reads.deciding!.works[0], pastProjects: Object.keys(contract.projectContext.pastProjects) }),
    refused("CalledBot", { ...contract.projectContext.bots[0], role: "unknown" }),
    refused("CalledBot", { ...contract.projectContext.bots[0], state: "unknown" }),
    refused("Work", noGoal),
    refused("Work", { ...work, unknown: null }),
    refused("Work", { ...work, project: null }),
    refused("Work", { ...work, budget: { ...work.budget, until: "soon" } }),
    refused("Chunk", { ...work.chunks[0], state: "unknown" }),
    refused("ReadResult", { ...reads.question, listening: "unknown" }),
    refused("ListRow", { kind: "chunk", decisionId: "d-who" }),
    refused("SheetBody", { kind: "table", columns: ["곳"], rows: [[1]] }),
    refused("EngineSettings", { ...methods.updateEngines.params, plan: { model: "sample-model" } }),
    refused("UpdateEnginesParams", { ...methods.updateEngines.params, expected: { on: ["codex"] } }),
  ])).toBe("");
});

it("names the methods and lists the values as the Gateway does", () => {
  const names = Object.fromEntries(Object.entries(methods).map(([name, sample]) => [name, (sample as { method: string }).method]));
  expect(names).toEqual(AKRA_WORK_METHODS);
  expect(contract.changed).toEqual({ method: AKRA_WORK_CHANGED, params: {} });
  expect(contract.values).toEqual({ workStage: WORK_STAGES, chunkState: CHUNK_STATES, rowMark: ROW_MARKS, engine: ENGINES, listening: LISTENING, role: BOT_ROLES, attemptState: ATTEMPT_STATES });
});

it("draws different works from the same four parts, and a short question has no sheet", () => {
  expect(reads.question?.works).toEqual([]);
  expect(new Set(works.flatMap(({ work }) => work.sheet.map((part) => part.body.kind)))).toEqual(new Set(["text", "list", "facts", "table"]));
  for (const { work } of works) {
    for (const { body } of work.sheet) {
      if (body.kind !== "list" && body.kind !== "facts") continue;
      for (const row of body.rows) {
        if (row.kind === "chunk") expect(work.chunks.map((each) => each.id)).toContain(row.chunkId);
        if (row.kind === "decision") expect(work.decisions.map((each) => each.id)).toContain(row.decisionId);
      }
    }
  }
});

it("knows the messages that Akra sent, and not one that is only written", () => {
  expect([...akraMessageIds(methods.throws.result)]).toEqual(["msg-1", "msg-3", "msg-2", "msg-4"]);
  expect(akraMessageIds({ throws: [methods.throw.result] }).size).toBe(0);
});

it("starts with dot off and cannot turn on what is not ready", () => {
  const first = methods.readEngines.result as EnginesResult;
  expect(first.settings.on).toEqual(["codex"]);
  expect(ENGINES.filter((engine) => !first.ready.includes(engine))).toEqual(["claude", "tunnel"]);
});
