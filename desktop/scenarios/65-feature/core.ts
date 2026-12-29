// plan 65: "기획하고 구현해 줘" 한마디가 끝까지 가는 길이다. 생각은 전문 봇이 한다: 기획 봇이 정할 것을 펼치고,
// 쪼개기 봇이 PR 크기로 나누고, 개발 봇이 만들고, 검토 봇이 견준다. 결과물은 저장소에 남고 Akra 는 영수증 한 줄만 받아 다음 봇을 부른다.
// 모두 지어낸 값이다. 모델도 Gateway 도 부르지 않는다. 시간은 `tick` 이 1초씩 옮기는 순수 함수이다: 그림이 늘 같다.
export interface Decision {
  readonly id: string;
  readonly ask: string;
  /** 비어 있으면 아직 정하지 않았다. */
  readonly answer: string;
  /** 누가 정했는가: 지난 프로젝트의 결정, 봇의 조사, 사람. */
  readonly by: "지난 결정" | "조사" | "나";
  readonly from: string;
  /** 조사가 끝나는 시각과 그때의 답이다. */
  readonly due?: readonly [at: number, answer: string];
  readonly changed?: boolean;
}
export type ChunkState = "wait" | "building" | "checking" | "fixing" | "done" | "dropped";
export interface Chunk {
  readonly id: string;
  readonly title: string;
  /** 먼저 끝나야 하는 조각이다. */
  readonly needs: readonly string[];
  /** 지켜야 하는 결정이다. 결정이 바뀌면 여기에 적은 조각만 다시 본다. */
  readonly keeps: readonly string[];
  readonly state: ChunkState;
  readonly left: number;
  readonly note?: string;
}
export interface Said { readonly who: "me" | "akra"; readonly text: string; readonly tag?: string }
/** 봇이 Akra 에게 돌려준 한 줄과, Akra 가 그것을 보고 부른 다음이다. 사람이 "다음 해 주세요" 라고 하던 일이다. */
export interface Receipt { readonly from: string; readonly text: string; readonly next: string; readonly kind: "next" | "fix" | "cut" | "end" }
/** 조각을 만들기 전에 일하는 봇이다. */
export interface Desk { readonly bot: "기획 봇" | "쪼개기 봇"; readonly doing: string; readonly left: number }
export interface World {
  readonly clock: number;
  readonly said: readonly Said[];
  readonly goal: string | null;
  readonly decisions: readonly Decision[];
  readonly chunks: readonly Chunk[];
  readonly receipts: readonly Receipt[];
  readonly desk: Desk | null;
  /** 봇들이 읽고 쓴 토큰이다. 지어낸 값이다. */
  readonly spent: number;
  /** 전체 확인에 남은 시간이다. 0 이면 끝났고, null 이면 아직 하지 않는다. */
  readonly final: number | null;
}
export type Place = "below" | "page";

const EMPTY: World = { clock: 0, said: [], goal: null, decisions: [], chunks: [], receipts: [], desk: null, spent: 0, final: null };
const speak = (world: World, text: string, tag?: string): World => ({ ...world, said: [...world.said, { who: "akra", text, ...(tag ? { tag } : {}) }] });
const route = (world: World, kind: Receipt["kind"], from: string, text: string, next: string): World => ({ ...world, receipts: [...world.receipts, { kind, from, text, next }] });
/** 봇 하나가 일을 마칠 때 읽고 쓴 양이다. 지어낸 값이다. */
const SPENT = { 기획: 120_000, 조사: 60_000, 쪼개기: 40_000, 개발: 180_000, 검토: 50_000 } as const;
const spend = (world: World, role: keyof typeof SPENT): World => ({ ...world, spent: world.spent + SPENT[role] });

const DECISIONS: readonly Decision[] = [
  { id: "who", ask: "누가 쓰나", answer: "체험을 마친 사람만", by: "지난 결정", from: "키캡 후기" },
  { id: "photo", ask: "사진", answer: "3장까지", by: "지난 결정", from: "키캡 후기" },
  { id: "star", ask: "별점", answer: "넣지 않음. 별점이 있으면 글이 짧아졌음", by: "지난 결정", from: "키캡 후기" },
  { id: "erase", ask: "지우기", answer: "쓴 사람과 운영자", by: "지난 결정", from: "키캡 후기" },
  { id: "nudge", ask: "써 달라는 알림", answer: "다음 날 한 번만", by: "지난 결정", from: "러닝 모임" },
  { id: "store", ask: "저장하는 곳", answer: "", by: "조사", from: "탐색 봇이 코드에서 확인", due: [6, "예약 기록에 이어 붙임"] },
  { id: "abuse", ask: "나쁜 글", answer: "", by: "조사", from: "리서치 봇이 비슷한 서비스 8곳을 봄", due: [8, "신고가 오면 가리고 운영자가 봄"] },
  { id: "place", ask: "보이는 곳", answer: "", by: "나", from: "" },
];
const CHUNKS: readonly Chunk[] = [
  { id: "store", title: "후기를 저장한다", needs: [], keeps: ["who", "store", "erase"], state: "wait", left: 4 },
  { id: "write", title: "후기를 쓰는 화면과 알림", needs: ["store"], keeps: ["who", "star", "nudge"], state: "wait", left: 4 },
  { id: "show", title: "후기를 보여 준다", needs: ["store"], keeps: ["place"], state: "wait", left: 5 },
  { id: "photo", title: "사진을 올린다", needs: ["write"], keeps: ["photo"], state: "wait", left: 6 },
  { id: "abuse", title: "신고하고 가린다", needs: ["show"], keeps: ["abuse", "erase"], state: "wait", left: 4 },
];
/** 확인에서 걸리는 조각이다. 봇은 되었다고 했지만 결정과 다르다. */
const CAUGHT: Readonly<Record<string, string>> = { write: "예약을 취소한 사람도 쓸 수 있음. \"체험을 마친 사람만\" 과 다름" };

export const open = (world: World) => world.decisions.filter((each) => !each.answer);
export const needsMe = (world: World) => open(world).some((each) => each.by === "나");
const alive = (world: World) => world.chunks.filter((each) => each.state !== "dropped");
export const finished = (world: World) => alive(world).filter((each) => each.state === "done").length;
export const busy = (each: Chunk) => each.state === "building" || each.state === "checking" || each.state === "fixing";
const number = (world: World, id: string) => world.chunks.findIndex((each) => each.id === id) + 1;

export function nextLine(world: World): string | null {
  if (!world.goal) return "말랭이 체험에 후기 기능을 기획하고 구현해 줘";
  if (!world.chunks.length || world.final === 0) return null;
  const photo = world.decisions.find((each) => each.id === "photo");
  if (!photo?.changed && finished(world) >= 1) return "아, 사진은 빼자";
  return "지금 어디까지 됐어?";
}

export function say(world: World, text: string): World {
  const heard: World = { ...world, said: [...world.said, { who: "me", text }] };
  if (!world.goal) return speak({ ...heard, goal: "체험한 사람이 후기를 남길 수 있다", desk: { bot: "기획 봇", doing: "지난 결정을 빌려 정할 것을 펼친다", left: 3 } },
    "기획 봇에게 맡겼습니다. 꼭 정하실 것만 여쭙겠습니다.");
  if (/사진/.test(text) && /빼|없/.test(text)) return dropPhoto(heard);
  const working = world.chunks.filter(busy).map((each) => `"${each.title}"`).join(", ");
  if (!world.chunks.length) return speak(heard, world.desk ? `아직 만들지 않습니다. ${world.desk.bot}이 일하고 있습니다.` : `아직 만들지 않습니다. 정할 것이 ${open(world).length}개 남았습니다.`);
  return speak(heard, world.final === 0 ? "모두 끝났습니다." : `조각 ${alive(world).length}개 가운데 ${finished(world)}개가 끝났습니다. 지금은 ${working || "다음 조각"} 차례입니다.`);
}

/** 결정 하나가 바뀐다. 그 결정에 기댄 조각만 고친다. */
function dropPhoto(world: World): World {
  const decisions = world.decisions.map((each) => (each.id === "photo" ? { ...each, answer: "받지 않음", by: "나" as const, from: "방금 하신 말", changed: true } : each));
  const photo = world.chunks.find((each) => each.id === "photo");
  if (!photo || photo.state === "dropped") return speak({ ...world, decisions }, "사진을 받지 않는 것으로 적었습니다.");
  const chunks = world.chunks.map((each) => (each.id === "photo" ? { ...each, state: "dropped" as const, note: "결정이 바뀌어 뺌" } : each));
  return speak(route({ ...world, decisions, chunks }, "cut", "나", "사진은 받지 않는다", `사진에 기댄 ${number(world, "photo")}번만 멈춤`),
    "사진을 뺐습니다. 여기에 기댄 조각은 하나뿐이라 그것만 멈췄습니다. 나머지는 그대로 만듭니다.");
}

export function choose(world: World, place: Place): World {
  if (!needsMe(world)) return world;
  const answer = place === "below" ? "체험 소개 바로 아래" : "따로 모은 페이지";
  return speak({ ...world, said: [...world.said, { who: "me", text: answer }], decisions: world.decisions.map((each) => (each.id === "place" ? { ...each, answer, from: "방금 고름" } : each)) },
    "기획에 적었습니다. 이제 나누기, 만들기, 검토를 차례로 맡깁니다. 꼭 정하실 것이 생기면 여쭙겠습니다.");
}

/** 1초가 지난다: 봇이 일하고, 영수증이 오면 Akra 가 다음 봇을 부른다. */
export function tick(world: World): World {
  let next: World = { ...world, clock: world.goal ? world.clock + 1 : world.clock };
  if (next.desk) return next.desk.left > 1 ? { ...next, desk: { ...next.desk, left: next.desk.left - 1 } } : leave(next, next.desk.bot);
  const arrived = next.decisions.filter((each) => each.due && !each.answer && next.clock >= each.due[0]);
  next = { ...next, decisions: next.decisions.map((each) => (arrived.includes(each) ? { ...each, answer: each.due![1] } : each)) };
  for (const each of arrived) next = route(spend(next, "조사"), "next", each.id === "store" ? "탐색 봇" : "리서치 봇", `"${each.ask}" 에 답함`, "기획에 적음");
  if (next.decisions.length && !open(next).length && !next.chunks.length) return { ...next, desk: { bot: "쪼개기 봇", doing: "기획을 읽고 PR 크기로 나눈다", left: 3 } };
  for (const { id } of next.chunks) next = step(next, id);
  next = start(next);
  if (next.chunks.length && next.final === null && alive(next).every((each) => each.state === "done")) return { ...next, final: 3 };
  if (next.final) next = { ...next, final: next.final - 1 };
  if (next.final === 0 && world.final === 1) next = speak(route(spend(next, "검토"), "end", "검토 봇", "합친 것이 기획 8개와 같음", "끝"), `말랭이 체험에 후기 기능이 생겼습니다. PR ${finished(next)}개를 합쳤고, 정한 것 8개를 모두 지킵니다.`, "먼저 알림");
  return next;
}

/** 책상의 봇이 결과물을 저장소에 두고 한 줄만 돌려준다. */
function leave(world: World, bot: Desk["bot"]): World {
  if (bot === "기획 봇") return speak(route(spend({ ...world, desk: null, decisions: DECISIONS }, "기획"), "next", bot, "정할 것 8개. 5개 채움, 2개 조사, 1개는 사람", "탐색 봇과 리서치 봇"), "정할 것 8개 가운데 하나만 정해 주세요. 나머지는 지난 결정과 조사로 채웁니다.");
  return start(spend({ ...world, desk: null, chunks: CHUNKS }, "쪼개기"), "쪼개기 봇", "조각 5개와 순서");
}

const patch = (world: World, id: string, change: Partial<Chunk>): World => ({ ...world, chunks: world.chunks.map((each) => (each.id === id ? { ...each, ...change } : each)) });

function step(world: World, id: string): World {
  const chunk = world.chunks.find((each) => each.id === id)!;
  if (!busy(chunk)) return world;
  if (chunk.left > 1) return patch(world, id, { left: chunk.left - 1 });
  if (chunk.state !== "checking") return patch(spend(world, "개발"), id, { state: "checking", left: 2 });
  const caught = CAUGHT[id];
  if (caught && !chunk.note) return route(patch(spend(world, "검토"), id, { state: "fixing", left: 3, note: caught }), "fix", "검토 봇", `${number(world, id)}번이 기획과 다름`, "같은 조각을 개발 봇에게 돌려보냄");
  return patch(spend(world, "검토"), id, { state: "done", left: 0, ...(chunk.note ? { note: "한 번 고친 뒤 통과" } : {}) });
}

/** 앞의 조각이 끝난 것만 시작한다. 함께 도는 것은 둘까지이다. 영수증과 순서만 본다: 조각의 내용은 읽지 않는다. */
function start(world: World, from = "검토 봇", text?: string): World {
  const done = new Set(world.chunks.filter((each) => each.state === "done").map((each) => each.id));
  const room = 2 - world.chunks.filter(busy).length;
  const ready = world.chunks.filter((each) => each.state === "wait" && each.needs.every((id) => done.has(id))).slice(0, Math.max(0, room));
  if (!ready.length) return world;
  const names = ready.map((each) => `${number(world, each.id)}번`).join("과 ");
  const before = [...new Set(ready.flatMap((each) => each.needs))].map((id) => `${number(world, id)}번`).join(", ");
  const started = ready.reduce((now, each) => patch(now, each.id, { state: "building" }), world);
  return route(started, "next", from, text ?? `${before} 통과`, `${names}을 개발 봇에게`);
}

/** Akra 가 지금 읽는 전부이다: 이룰 문장, 도는 일, 마지막 영수증. 지난 영수증과 결과물은 저장소에 있고 필요할 때만 꺼낸다. */
export function holding(world: World): readonly string[] {
  if (!world.goal) return [];
  const running = world.chunks.filter(busy).map((each) => `${number(world, each.id)}번 ${each.state === "checking" ? "검토 봇" : "개발 봇"}`);
  const last = world.receipts.at(-1);
  return [world.goal, world.desk ? `${world.desk.bot} 일하는 중` : running.join(", ") || (needsMe(world) ? "사람의 답을 기다림" : world.final ? "검토 봇이 전체를 봄" : "도는 일 없음"), ...(last ? [`${last.from}: ${last.text}`] : [])];
}
/** 한국어 글자 수로 어림한다. */
export const roughTokens = (lines: readonly string[]) => lines.reduce((sum, each) => sum + each.length, 0);

export const STAGES = ["start", "plan", "ask", "split", "build", "fix", "change", "done"] as const;
export type StageName = (typeof STAGES)[number];

const until = (world: World, stop: (now: World) => boolean): World => { let now = world; for (let second = 0; second < 90 && !stop(now); second += 1) now = tick(now); return now; };
const has = (world: World, id: string, ...states: ChunkState[]) => world.chunks.some((each) => each.id === id && states.includes(each.state));

export function worldAt(stage: string): World {
  const plan = say(EMPTY, nextLine(EMPTY)!);
  const ask = until(plan, needsMe);
  const split = until(choose(until(ask, (now) => open(now).length === 1), "below"), (now) => now.desk !== null);
  const build = until(split, (now) => has(now, "write", "building"));
  const fix = until(build, (now) => has(now, "write", "fixing"));
  const change = say(fix, "아, 사진은 빼자");
  const at: Readonly<Record<StageName, World>> = { start: EMPTY, plan, ask, split, build, fix, change, done: until(change, (now) => now.final === 0) };
  return at[(STAGES as readonly string[]).includes(stage) ? (stage as StageName) : "start"];
}
