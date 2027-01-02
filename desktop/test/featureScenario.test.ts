// plan 65 의 큰 일 시안이다: 조각 사이의 판단 규칙이 그림과 같은지 본다.
import { expect, it } from "vitest";

import { choose, finished, needsMe, nextLine, open, say, STAGES, tick, worldAt, type World } from "../scenarios/65-feature/core";
import { canDo, ENGINES, setEngine, useEngines } from "../scenarios/65-feature/engines";
import { STAGES as SHEETS, stateAt, view } from "../scenarios/65-feature/sheet";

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
  const { decisions, chunks } = worldAt("build");
  const kept = new Set(chunks.flatMap((each) => each.keeps));
  expect(decisions.filter((each) => !kept.has(each.id)).map((each) => each.id)).toEqual([]);
});

it("사용자에게 보이는 글에 안에서 쓰는 것의 이름이 없다", () => {
  for (const name of SHEETS) {
    const { said, goal, blocks, ask } = view(stateAt(name));
    expect(JSON.stringify([said, goal, blocks, ask])).not.toMatch(/dot|Codex|봇|영수증/i);
  }
});

it("한 장의 구성은 일마다 다르고, 짧은 물음에는 열리지 않는다", () => {
  const titles = (name: string) => view(stateAt(name)).blocks.map((each) => each.id);
  expect(new Set(["again", "research", "bug"].map((name) => titles(name).join())).size).toBe(3);
  expect(view(stateAt("quick")).goal).toBeNull();
});

it("사용자의 말이 표의 칸을 더하고 줄을 뺀다", () => {
  const places = (name: string) => view(stateAt(name)).blocks.find((each) => each.kind === "table")!;
  const [before, after] = [places("research"), places("column")];
  expect(after.columns).toEqual([...before.columns, "바비큐"]);
  expect(after.rows.map((row) => row[0])).toEqual(["가평", "양양"]);
  for (const row of after.rows) expect(row).toHaveLength(after.columns.length);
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

it("Akra 가 던진 말마다 dot 이 답하지는 않아도 일은 끝난다", () => {
  const { room, final } = worldAt("done");
  expect(room.filter((each) => each.who === "dot").length).toBeLessThan(room.filter((each) => each.who === "akra").length);
  expect(final).toBe(0);
});

it("지금은 dot 과 Codex 만 켜고 끌 수 있다", () => {
  for (const each of ENGINES) setEngine(each.id, true);
  expect([...useEngines.getState().on].sort()).toEqual(["codex", "dot"]);
  setEngine("dot", false);
  expect(useEngines.getState().on).toEqual(["codex"]);
});

it("기획과 검토는 결과를 돌려주는 곳에만 맡기고, 만들기는 dot 에게 먼저 맡긴다", () => {
  const all = ENGINES.map((each) => each.id);
  expect(canDo("plan", all)).toEqual(["codex"]);
  expect(canDo("review", all)).toEqual(["codex"]);
  expect(canDo("build", all)).toEqual(["dot", "codex"]);
  expect(canDo("plan", ["dot"])).toEqual([]);
  expect(worldAt("split").room).toEqual([]);
});

const answerOf = (world: World, id: string) => world.decisions.find((each) => each.id === id)?.answer;
const thrown = (world: World) => world.room.filter((each) => each.who === "akra").map((each) => each.text).join("\n");
const result = (world: World) => JSON.stringify(view({ job: "feature", world }).blocks.find((each) => each.id === "result"));

it.each([["below", "체험 소개 바로 아래"], ["page", "따로 모은 페이지"]] as const)("고른 자리 %s 가 던진 말과 끝난 한 장에 그대로 있다", (place, text) => {
  const world = run(choose(worldAt("ask"), place), 90);
  const other = place === "below" ? "따로 모은 페이지" : "체험 소개 바로 아래";
  expect(world.final).toBe(0);
  for (const each of [thrown(world), result(world)]) { expect(each).toContain(text); expect(each).not.toContain(other); }
});

const finish = (world: World) => run(needsMe(run(world, 10)) ? choose(run(world, 10), "below") : world, 120);
it.each(["plan", "ask", "split", "build", "again"])("%s 에서 사진을 빼면 사진을 만들지도 시키지도 않는다", (stage) => {
  const world = finish(say(worldAt(stage), "사진은 빼자"));
  expect(world.final).toBe(0);
  expect(answerOf(world, "photo")).toBe("받지 않음");
  expect(world.chunks.some((each) => each.id === "photo" && each.state === "done")).toBe(false);
  expect(thrown(world)).not.toContain("사진을 3장까지");
  expect(result(world)).not.toContain("사진");
});

it.each(["plan", "ask", "split", "build", "again"])("%s 에서 뺐다가 다시 넣으면 사진을 만든다", (stage) => {
  const world = finish(say(say(worldAt(stage), "사진은 빼자"), "사진 다시 넣자"));
  expect(world.final).toBe(0);
  expect(answerOf(world, "photo")).toBe("3장까지");
  expect(world.chunks.filter((each) => each.id === "photo").map((each) => each.state)).toEqual(["done"]);
  expect(result(world)).toContain("사진은 3장까지");
});

it("이미 합친 사진을 빼면 되돌리는 조각을 더하고 처음부터 다시 확인한다", () => {
  const world = say(finish(worldAt("ask")), "사진은 빼자");
  expect(world.final).toBeNull();
  const after = run(world, 60);
  expect(after.final).toBe(0);
  expect(after.chunks.find((each) => each.id === "unphoto")?.state).toBe("done");
  expect(result(after)).not.toContain("사진");
});
