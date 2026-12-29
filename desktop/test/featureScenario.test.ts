// plan 65 의 큰 일 시안이다: 조각 사이의 판단 규칙이 그림과 같은지 본다.
import { expect, it } from "vitest";

import { choose, finished, holding, needsMe, nextLine, open, roughTokens, say, STAGES, tick, worldAt, type World } from "../scenarios/65-feature/core";

const run = (world: World, seconds: number) => { let now = world; for (let at = 0; at < seconds; at += 1) now = tick(now); return now; };

it("정할 것이 남아 있으면 아무 조각도 만들지 않는다", () => {
  const waiting = run(worldAt("plan"), 60);
  expect(open(waiting).map((each) => each.id)).toEqual(["place"]);
  expect(waiting.chunks).toEqual([]);
});

it("앞의 조각이 통과하기 전에는 다음 조각을 시작하지 않는다", () => {
  let world = choose(worldAt("ask"), "below");
  for (let second = 0; second < 90; second += 1) {
    world = tick(world);
    const done = new Set(world.chunks.filter((each) => each.state === "done").map((each) => each.id));
    for (const each of world.chunks) if (!["wait", "dropped"].includes(each.state)) expect(each.needs.every((id) => done.has(id))).toBe(true);
    expect(world.chunks.filter((each) => !["wait", "done", "dropped"].includes(each.state)).length).toBeLessThanOrEqual(2);
  }
  expect(world.final).toBe(0);
  expect(finished(world)).toBe(5);
});

it("결정이 바뀌면 그 결정에 기댄 조각만 뺀다", () => {
  const before = worldAt("again");
  const after = say(before, "아, 사진은 빼자");
  expect(after.chunks.filter((each, at) => each.state !== before.chunks[at]?.state).map((each) => each.id)).toEqual(["photo"]);
  expect(finished(run(after, 90))).toBe(4);
});

it("모든 단계가 만들어지고, 사람이 정한 것은 두 개뿐이다", () => {
  expect(new Set(STAGES.map((name) => JSON.stringify(worldAt(name)))).size).toBe(STAGES.length);
  const done = worldAt("done");
  expect(done.decisions.filter((each) => each.by === "나").map((each) => each.id)).toEqual(["photo", "place"]);
  expect(needsMe(done)).toBe(false);
  expect(nextLine(done)).toBeNull();
});

it("정한 것마다 맡은 조각이 있다", () => {
  const { decisions, chunks } = worldAt("throw");
  const kept = new Set(chunks.flatMap((each) => each.keeps));
  expect(decisions.filter((each) => !kept.has(each.id)).map((each) => each.id)).toEqual([]);
});

it("일이 길어져도 Akra 가 들고 있는 것은 커지지 않는다", () => {
  let world = choose(worldAt("ask"), "below");
  const sizes: number[] = [];
  for (let second = 0; second < 90; second += 1) { world = tick(world); sizes.push(roughTokens(holding(world))); }
  expect(world.receipts.length).toBeGreaterThan(6);
  expect(Math.max(...sizes)).toBeLessThan(100);
});

it("dot 이 끝났다고 말한 것만으로는 합치지 않는다", () => {
  let world = choose(worldAt("ask"), "below");
  for (let second = 0; second < 90; second += 1) {
    const before = world;
    world = tick(world);
    for (const each of world.chunks) if (each.state === "done" && before.chunks.find(({ id }) => id === each.id)?.state !== "done") {
      expect(before.chunks.find(({ id }) => id === each.id)?.state).toBe("looking");
      expect(each.note).toMatch(/PR #\d+/);
    }
  }
  expect(finished(world)).toBe(5);
});

it("던진 말마다 dot 이 답하지는 않고, 조용한 조각은 Codex 가 이어받는다", () => {
  const { chunks, room } = worldAt("done");
  expect(chunks.filter((each) => each.by === "Codex").map((each) => each.id)).toEqual(["show"]);
  expect(room.filter((each) => each.who === "dot").length).toBeLessThan(room.filter((each) => each.who === "akra").length);
});
