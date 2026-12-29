import { readFileSync } from "node:fs";
import { expect, it } from "vitest";

import {
  AKRA_WORK_CHANGED, AKRA_WORK_METHODS, CHUNK_STATES, ENGINES, ROW_MARKS, WORK_STAGES,
  type AnswerParams, type Chunk, type Decision, type EngineSettings, type EnginesResult, type Question, type ReadParams,
  type ReadResult, type Said, type SayParams, type SayResult, type SheetPart, type Work, type WorkView,
} from "../src/shared/akraWork";

/** Rust 의 `akra_work_host_port.rs` 시험이 같은 파일을 읽는다. */
const contract = JSON.parse(readFileSync(new URL("../../tests/fixtures/akra_work_contract_v1.json", import.meta.url), "utf8"));
const { methods } = contract;
const reads = methods.read.results as Record<string, ReadResult>;
const works = Object.values(reads).flatMap((result) => result.works);

/** 타입의 칸이 바뀌면 여기의 타입 검사가, 본보기의 칸이 바뀌면 시험이 실패한다. */
function expectFields<T extends object>(value: T, shape: Record<keyof T, true>): void {
  expect(Object.keys(value).sort()).toEqual(Object.keys(shape).sort());
}

it("names every method and the notification as the Gateway does", () => {
  const names = Object.fromEntries(Object.entries(methods).map(([name, sample]) => [name, (sample as { method: string }).method]));
  expect(names).toEqual(AKRA_WORK_METHODS);
  expect(contract.changed).toEqual({ method: AKRA_WORK_CHANGED, params: {} });
});

it("sends and reads the fields that the Gateway knows", () => {
  expectFields<SayParams>(methods.say.params, { text: true, workspace: true });
  expectFields<SayResult>(methods.say.result, { number: true });
  expectFields<AnswerParams>(methods.answer.params, { workId: true, questionId: true, optionId: true });
  expectFields<ReadParams>(methods.read.params, { after: true });
  expectFields<EngineSettings>(methods.updateEngines.params, { on: true, dotId: true, plan: true });
  expectFields<EnginesResult>(methods.readEngines.result, { settings: true, ready: true });
  for (const result of Object.values(reads)) {
    expectFields<ReadResult>(result, { said: true, works: true });
    for (const said of result.said) expectFields<Said>(said, { number: true, who: true, text: true, at: true, workId: true, workspace: true, answers: true });
  }
  for (const view of works) {
    expectFields<WorkView>(view, { work: true, dotRoom: true });
    expectFields<Work>(view.work, {
      id: true, version: true, project: true, repository: true, goal: true, check: true, revision: true, stage: true,
      decisions: true, chunks: true, questions: true, sheet: true, budget: true,
    });
    for (const each of view.work.decisions) expectFields<Decision>(each, { id: true, ask: true, answer: true, by: true, source: true, check: true, revision: true, locked: true });
    for (const each of view.work.chunks) {
      expectFields<Chunk>(each, {
        id: true, title: true, task: true, needs: true, keeps: true, expectedLines: true, model: true, revision: true,
        state: true, note: true, attemptId: true, pull: true,
      });
    }
    for (const each of view.work.questions) expectFields<Question>(each, { id: true, decisionId: true, text: true, options: true });
    for (const each of view.work.sheet) expectFields<SheetPart>(each, { id: true, title: true, folded: true, body: true });
  }
});

it("draws different works from the same four parts, and a short question has no sheet", () => {
  expect(reads.question?.works).toEqual([]);
  expect(new Set(works.flatMap(({ work }) => work.sheet.map((part) => part.body.kind)))).toEqual(new Set(["text", "list", "facts", "table"]));
  for (const { work } of works) {
    expect(WORK_STAGES).toContain(work.stage);
    for (const { state } of work.chunks) expect(CHUNK_STATES).toContain(state);
    for (const { body } of work.sheet) {
      if (body.kind !== "list" && body.kind !== "facts") continue;
      for (const row of body.rows) {
        if (row.kind === "chunk") expect(work.chunks.map((each) => each.id)).toContain(row.chunkId);
        else if (row.kind === "decision") expect(work.decisions.map((each) => each.id)).toContain(row.decisionId);
        else if (row.mark) expect(ROW_MARKS).toContain(row.mark);
      }
    }
  }
});

it("starts with dot off and cannot turn on what is not ready", () => {
  const first = methods.readEngines.result as EnginesResult;
  expect(first.settings.on).toEqual(["codex"]);
  expect(ENGINES.filter((engine) => !first.ready.includes(engine))).toEqual(["claude", "tunnel"]);
});
