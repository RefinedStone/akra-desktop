// plan 65: "기획하고 구현해 줘" 한마디가 끝까지 가는 길이다. 생각과 만들기는 봇이 한다. 먼저 dot 에게 던진다: 사람이 쓰던 그 대화방에
// Akra 가 말을 걸고, 결과를 보장받지 않는다. Akra 는 dot 의 말을 믿지 않고 저장소를 본 뒤 다음 말을 정한다.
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
/** `thrown` 던짐, `looking` 저장소를 봄, `again` 다시 말함, `quiet` 답도 흔적도 없음. */
export type ChunkState = "wait" | "thrown" | "looking" | "again" | "quiet" | "done" | "dropped";
export type Engine = "dot" | "Codex";
export interface Chunk {
  readonly id: string;
  readonly title: string;
  /** 먼저 끝나야 하는 조각이다. */
  readonly needs: readonly string[];
  /** 지켜야 하는 결정이다. 결정이 바뀌면 여기에 적은 조각만 다시 본다. */
  readonly keeps: readonly string[];
  readonly state: ChunkState;
  /** 누가 만드는가. 처음은 늘 dot 이다. */
  readonly by: Engine;
  /** 대본의 몇째 줄까지 왔는가와, 다음 줄까지 남은 시간이다. */
  readonly beat: number;
  readonly left: number;
  readonly note?: string;
}
export interface Said { readonly who: "me" | "akra"; readonly text: string; readonly tag?: string }
/** dot 방의 말이다. Akra 의 말도 사용자의 이름으로 간다. */
export interface RoomLine { readonly who: "akra" | "dot"; readonly text: string }
/** Akra 가 본 것 한 줄과, 그것을 보고 부른 다음이다. 사람이 "다음 해 주세요" 라고 하던 일이다. */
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
  readonly room: readonly RoomLine[];
  /** 전체 확인에 남은 시간이다. 0 이면 끝났고, null 이면 아직 하지 않는다. */
  readonly final: number | null;
}
export type Place = "below" | "page";

const EMPTY: World = { clock: 0, said: [], goal: null, decisions: [], chunks: [], receipts: [], desk: null, room: [], final: null };
const speak = (world: World, text: string, tag?: string): World => ({ ...world, said: [...world.said, { who: "akra", text, ...(tag ? { tag } : {}) }] });
const route = (world: World, kind: Receipt["kind"], from: string, text: string, next: string): World => ({ ...world, receipts: [...world.receipts, { kind, from, text, next }] });
const inRoom = (world: World, who: RoomLine["who"], text: string): World => ({ ...world, room: [...world.room, { who, text }] });

const DECISIONS: readonly Decision[] = [
  { id: "who", ask: "누가 쓰나", answer: "체험을 마친 사람만", by: "지난 결정", from: "키캡 후기" },
  { id: "photo", ask: "사진", answer: "3장까지", by: "지난 결정", from: "키캡 후기" },
  { id: "star", ask: "별점", answer: "넣지 않음. 별점이 있으면 글이 짧아졌음", by: "지난 결정", from: "키캡 후기" },
  { id: "erase", ask: "지우기", answer: "쓴 사람과 운영자", by: "지난 결정", from: "키캡 후기" },
  { id: "nudge", ask: "써 달라는 알림", answer: "다음 날 한 번만", by: "지난 결정", from: "러닝 모임" },
  { id: "store", ask: "저장하는 곳", answer: "", by: "조사", from: "탐색 봇 (Codex) 이 코드에서 확인", due: [6, "예약 기록에 이어 붙임"] },
  { id: "abuse", ask: "나쁜 글", answer: "", by: "조사", from: "리서치 봇 (dot) 이 서비스 8곳을 봄", due: [8, "신고가 오면 가리고 운영자가 봄"] },
  { id: "place", ask: "보이는 곳", answer: "", by: "나", from: "" },
];
const chunk = (id: string, title: string, needs: readonly string[], keeps: readonly string[]): Chunk => ({ id, title, needs, keeps, state: "wait", by: "dot", beat: 0, left: 0 });
const CHUNKS: readonly Chunk[] = [
  chunk("store", "후기를 저장한다", [], ["who", "store", "erase"]),
  chunk("write", "후기를 쓰는 화면과 알림", ["store"], ["who", "star", "nudge"]),
  chunk("show", "후기를 보여 준다", ["store"], ["place"]),
  chunk("photo", "사진을 올린다", ["write"], ["photo"]),
  chunk("abuse", "신고하고 가린다", ["show"], ["abuse", "erase"]),
];
/** Akra 가 dot 방에 던지는 말이다. 사람이 쓰는 말과 같고, 결과의 모양을 요구하지 않는다. */
const ASK: Readonly<Record<string, string>> = {
  store: "말랭이 체험에 후기를 저장하는 부분만 만들어 PR 로 올려 주세요. 예약 기록에 이어 붙이고, 체험을 마친 사람만 씁니다.",
  write: "#41 합쳤습니다. 다음은 후기를 쓰는 화면과, 다음 날 한 번 보내는 알림입니다. 별점은 넣지 않습니다.",
  show: "후기를 체험 소개 바로 아래에 보여 주는 부분도 부탁합니다. 앞의 것과 따로 PR 하나로 해 주세요.",
  photo: "이제 후기에 사진을 3장까지 올리게 해 주세요.",
  abuse: "마지막으로, 신고가 오면 후기를 가리고 운영자가 보게 해 주세요.",
};
interface Beat {
  readonly after: number;
  readonly state: ChunkState;
  readonly by?: Engine;
  readonly note?: string;
  readonly room?: readonly RoomLine[];
  readonly receipt?: readonly [text: string, next: string];
}
const dot = (text: string): RoomLine => ({ who: "dot", text });
const akra = (text: string): RoomLine => ({ who: "akra", text });
/** 던진 뒤에 생기는 일이다. dot 은 잘하기도, 틀리기도, 말만 하기도, 답이 없기도 하다. */
const SCRIPT: Readonly<Record<string, readonly Beat[]>> = {
  store: [
    { after: 2, state: "thrown", room: [dot("네, 해 볼게요")] },
    { after: 3, state: "looking", room: [dot("올렸어요! PR #41")] },
    { after: 2, state: "done", note: "PR #41 · CI 통과 · 검토 통과" },
  ],
  write: [
    { after: 3, state: "looking", room: [dot("다 됐어요 👍")], note: "링크는 없지만 저장소에서 PR #42 를 찾음" },
    { after: 2, state: "again", note: "PR #42: 예약을 취소한 사람도 쓸 수 있음", room: [akra("#42 봤습니다. 예약을 취소한 사람도 쓸 수 있습니다. 체험을 마친 사람만 쓰게 고쳐 주세요.")], receipt: ["2번이 기획과 다름", "dot 에게 다시 말함"] },
    { after: 4, state: "looking", note: "답은 없지만 #42 에 새 커밋이 생김" },
    { after: 2, state: "done", note: "PR #42 · 한 번 다시 말한 뒤 통과" },
  ],
  show: [
    { after: 4, state: "quiet", note: "답도 PR 도 없음", room: [akra("후기를 보여 주는 부분은 어디까지 되었나요?")], receipt: ["3번에 답도 PR 도 없음", "dot 에게 한 번 물음"] },
    { after: 4, state: "thrown", by: "Codex", note: "두 번 조용해서 Codex 가 이어받음", room: [akra("후기를 보여 주는 부분은 다른 곳에 맡기겠습니다. 하지 않으셔도 됩니다.")], receipt: ["3번이 아직 조용함", "Codex 에게 넘김"] },
    { after: 4, state: "looking", note: "PR #43" },
    { after: 2, state: "done", note: "PR #43 · Codex 가 만듦 · 통과" },
  ],
  photo: [
    { after: 4, state: "looking", room: [dot("사진도 됩니다. #44")] },
    { after: 2, state: "done", note: "PR #44 · 통과" },
  ],
  abuse: [
    { after: 3, state: "looking", room: [dot("신고 기능 끝냈습니다!")] },
    { after: 2, state: "again", note: "끝났다고 했지만 PR 이 없음", room: [akra("저장소에 PR 이 보이지 않습니다. PR 로 올려 주세요.")], receipt: ["5번은 말만 있고 PR 이 없음", "dot 에게 다시 말함"] },
    { after: 3, state: "looking", room: [dot("앗, 지금 올렸어요. #45")], note: "PR #45" },
    { after: 2, state: "done", note: "PR #45 · 한 번 다시 말한 뒤 통과" },
  ],
};

export const open = (world: World) => world.decisions.filter((each) => !each.answer);
export const needsMe = (world: World) => open(world).some((each) => each.by === "나");
const alive = (world: World) => world.chunks.filter((each) => each.state !== "dropped");
export const finished = (world: World) => alive(world).filter((each) => each.state === "done").length;
export const busy = (each: Chunk) => !["wait", "done", "dropped"].includes(each.state);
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
  if (!world.goal) return speak(inRoom({ ...heard, goal: "체험한 사람이 후기를 남길 수 있다", desk: { bot: "기획 봇", doing: "dot 이 지난 결정을 받아 정할 것을 펼친다", left: 3 } },
    "akra", "말랭이 체험에 후기 기능을 넣으려고 합니다. 만들기 전에 정할 것을 모두 뽑아 주세요. 키캡 후기와 러닝 모임에서 정한 것을 붙입니다."),
    "dot 에게 기획을 맡겼습니다. 꼭 정하실 것만 여쭙겠습니다.");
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
    "기획에 적었습니다. 이제 제가 dot 에게 하나씩 시키고, 결과를 보고 다음을 시킵니다.");
}

/** 1초가 지난다: 봇이 일하고, 영수증이 오면 Akra 가 다음 봇을 부른다. */
export function tick(world: World): World {
  let next: World = { ...world, clock: world.goal ? world.clock + 1 : world.clock };
  if (next.desk) return next.desk.left > 1 ? { ...next, desk: { ...next.desk, left: next.desk.left - 1 } } : leave(next, next.desk.bot);
  const arrived = next.decisions.filter((each) => each.due && !each.answer && next.clock >= each.due[0]);
  next = { ...next, decisions: next.decisions.map((each) => (arrived.includes(each) ? { ...each, answer: each.due![1] } : each)) };
  for (const each of arrived) next = route(next, "next", each.id === "store" ? "탐색 봇" : "리서치 봇", `"${each.ask}" 에 답함`, "기획에 적음");
  if (next.decisions.length && !open(next).length && !next.chunks.length) return { ...next, desk: { bot: "쪼개기 봇", doing: "dot 이 기획을 PR 크기로 나눈다", left: 3 }, room: [...next.room, akra("다 정했습니다. 이 기획을 PR 하나 크기로 나누고 순서를 정해 주세요.")] };
  for (const { id } of next.chunks) next = step(next, id);
  next = start(next);
  if (next.chunks.length && next.final === null && alive(next).every((each) => each.state === "done")) return { ...next, final: 3 };
  if (next.final) next = { ...next, final: next.final - 1 };
  if (next.final === 0 && world.final === 1) next = speak(route(next, "end", "검토 봇", "합친 것이 기획 8개와 같음", "끝"), `말랭이 체험에 후기 기능이 생겼습니다. PR ${finished(next)}개를 합쳤고, 정한 것 8개를 모두 지킵니다. 그동안 dot 에게 ${next.room.filter((each) => each.who === "akra").length}번 말했습니다.`, "먼저 알림");
  return next;
}

/** dot 의 글을 읽어 기획이나 조각의 모양으로 옮긴다. dot 에게 모양을 요구하지 않는다. */
function leave(world: World, bot: Desk["bot"]): World {
  if (bot === "기획 봇") return speak(route(inRoom({ ...world, desk: null, decisions: DECISIONS }, "dot", "정리했어요. 정할 게 8개쯤 돼요. 대부분은 키캡 때랑 같으면 될 것 같고, 저장하는 곳이랑 나쁜 글은 더 봐야 해요. 어디에 보일지는 직접 고르셔야 해요."),
    "next", bot, "정할 것 8개. 5개 채움, 2개 조사, 1개는 사람", "탐색 봇과 리서치 봇"), "정할 것 8개 가운데 하나만 정해 주세요. 나머지는 지난 결정과 조사로 채웁니다.");
  return start(inRoom({ ...world, desk: null, chunks: CHUNKS }, "dot", "5개면 될 것 같아요. 저장 먼저, 그다음 쓰기랑 보여 주기, 사진이랑 신고는 뒤에요."), "쪼개기 봇", "조각 5개와 순서");
}

const patch = (world: World, id: string, change: Partial<Chunk>): World => ({ ...world, chunks: world.chunks.map((each) => (each.id === id ? { ...each, ...change } : each)) });

/** 대본의 다음 줄로 간다. Akra 는 본 것만 적는다. */
function step(world: World, id: string): World {
  const now = world.chunks.find((each) => each.id === id)!;
  if (!busy(now)) return world;
  if (now.left > 1) return patch(world, id, { left: now.left - 1 });
  const { state, by, note, room = [], receipt } = SCRIPT[id]![now.beat]!;
  const moved = patch(world, id, { state, by: by ?? now.by, note: note ?? now.note, beat: now.beat + 1, left: SCRIPT[id]![now.beat + 1]?.after ?? 0 });
  const said = { ...moved, room: [...moved.room, ...room] };
  return receipt ? route(said, "fix", "확인", receipt[0], receipt[1]) : said;
}

/** 앞의 조각이 끝난 것만 던진다. 함께 도는 것은 둘까지이다. */
function start(world: World, from = "확인", text?: string): World {
  const done = new Set(world.chunks.filter((each) => each.state === "done").map((each) => each.id));
  const room = 2 - world.chunks.filter(busy).length;
  const ready = world.chunks.filter((each) => each.state === "wait" && each.needs.every((id) => done.has(id))).slice(0, Math.max(0, room));
  if (!ready.length) return world;
  const names = ready.map((each) => `${number(world, each.id)}번`).join("과 ");
  const before = [...new Set(ready.flatMap((each) => each.needs))].map((id) => `${number(world, id)}번`).join(", ");
  const started = ready.reduce((now, each) => inRoom(patch(now, each.id, { state: "thrown", left: SCRIPT[each.id]![0]!.after }), "akra", ASK[each.id]!), world);
  return route(started, "next", from, text ?? `${before} 통과, 합침`, `${names}을 dot 에게 던짐`);
}

export const STATE: Record<ChunkState, string> = { wait: "기다림", thrown: "던짐", looking: "저장소를 보는 중", again: "다시 말함", quiet: "조용함", done: "합침", dropped: "뺌" };

/** Akra 가 지금 읽는 전부이다: 이룰 문장, 도는 일, 마지막으로 본 것. 나머지는 저장소와 dot 방에 있고 필요할 때만 꺼낸다. */
export function holding(world: World): readonly string[] {
  if (!world.goal) return [];
  const running = world.chunks.filter(busy).map((each) => `${number(world, each.id)}번 ${each.by} ${STATE[each.state]}`);
  const last = world.receipts.at(-1);
  return [world.goal, world.desk ? `${world.desk.bot} 일하는 중` : running.join(", ") || (needsMe(world) ? "사람의 답을 기다림" : world.final ? "검토 봇이 전체를 봄" : "도는 일 없음"), ...(last ? [`${last.text} → ${last.next}`] : [])];
}
/** 한국어 글자 수로 어림한다. */
export const roughTokens = (lines: readonly string[]) => lines.reduce((sum, each) => sum + each.length, 0);

export const STAGES = ["start", "plan", "ask", "split", "throw", "again", "change", "takeover", "done"] as const;
export type StageName = (typeof STAGES)[number];

const until = (world: World, stop: (now: World) => boolean): World => { let now = world; for (let second = 0; second < 120 && !stop(now); second += 1) now = tick(now); return now; };
const has = (world: World, id: string, ...states: ChunkState[]) => world.chunks.some((each) => each.id === id && states.includes(each.state));

export function worldAt(stage: string): World {
  const plan = say(EMPTY, nextLine(EMPTY)!);
  const ask = until(plan, needsMe);
  const split = until(choose(until(ask, (now) => open(now).length === 1), "below"), (now) => now.desk !== null);
  const thrown = until(split, (now) => has(now, "write", "thrown"));
  const again = until(thrown, (now) => has(now, "write", "again"));
  const change = say(again, "아, 사진은 빼자");
  const takeover = until(change, (now) => now.chunks.some((each) => each.by === "Codex"));
  const at: Readonly<Record<StageName, World>> = { start: EMPTY, plan, ask, split, throw: thrown, again, change, takeover, done: until(takeover, (now) => now.final === 0) };
  return at[(STAGES as readonly string[]).includes(stage) ? (stage as StageName) : "start"];
}
