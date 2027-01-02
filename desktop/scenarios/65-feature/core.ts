// plan 65: "기획하고 구현해 줘" 한마디가 끝까지 가는 길이다. 안에서는 Akra 가 사람이 쓰던 dot 방에 말을 걸고, 저장소를 보고, 다음을 시킨다.
// 사용자에게는 이룰 것, 조각, 정한 것, 물음만 보인다. 방의 말 (`room`) 은 기존 dot 방을 열었을 때만 보인다.
// 모두 지어낸 값이다. 모델도 Gateway 도 부르지 않는다. 시간은 `tick` 이 1초씩 옮기는 순수 함수이다: 그림이 늘 같다.
import type { GatewayAnswer } from "../../src/renderer/scenario/scenarioBridge";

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
export type ChunkState = "wait" | "building" | "looking" | "again" | "done" | "dropped";
export interface Chunk {
  readonly id: string;
  readonly title: string;
  /** 먼저 끝나야 하는 조각이다. */
  readonly needs: readonly string[];
  /** 지켜야 하는 결정이다. 결정이 바뀌면 여기에 적은 조각만 다시 본다. */
  readonly keeps: readonly string[];
  readonly state: ChunkState;
  /** 대본의 몇째 줄까지 왔는가와, 다음 줄까지 남은 시간이다. */
  readonly beat: number;
  readonly left: number;
  readonly note?: string;
}
export interface Said { readonly who: "me" | "akra"; readonly text: string; readonly tag?: string }
/** dot 방의 말이다. Akra 의 말도 사용자의 이름으로 간다. */
export interface RoomLine { readonly who: "akra" | "dot"; readonly text: string }
/** 조각을 만들기 전에 일하는 봇이다. */
export interface Desk { readonly bot: "기획 봇" | "쪼개기 봇"; readonly doing: string; readonly left: number }
export interface World {
  readonly clock: number;
  readonly said: readonly Said[];
  readonly goal: string | null;
  readonly decisions: readonly Decision[];
  /** 사람이 사진에 대해 한 말이다. 기획보다 먼저 말해도 잃지 않는다. */
  readonly photo: "받지 않음" | "3장까지" | null;
  readonly chunks: readonly Chunk[];
  readonly desk: Desk | null;
  readonly room: readonly RoomLine[];
  /** 전체 확인에 남은 시간이다. 0 이면 끝났고, null 이면 아직 하지 않는다. */
  readonly final: number | null;
}
export type Place = "below" | "page";

export const EMPTY: World = { clock: 0, said: [], goal: null, decisions: [], photo: null, chunks: [], desk: null, room: [], final: null };
const speak = (world: World, text: string, tag?: string): World => ({ ...world, said: [...world.said, { who: "akra", text, ...(tag ? { tag } : {}) }] });
const inRoom = (world: World, who: RoomLine["who"], text: string): World => ({ ...world, room: [...world.room, { who, text }] });

const DECISIONS: readonly Decision[] = [
  { id: "who", ask: "누가 쓰나", answer: "체험을 마친 사람만", by: "지난 결정", from: "키캡 후기" },
  { id: "photo", ask: "사진", answer: "3장까지", by: "지난 결정", from: "키캡 후기" },
  { id: "star", ask: "별점", answer: "넣지 않음. 별점이 있으면 글이 짧아졌음", by: "지난 결정", from: "키캡 후기" },
  { id: "erase", ask: "지우기", answer: "쓴 사람과 운영자", by: "지난 결정", from: "키캡 후기" },
  { id: "nudge", ask: "써 달라는 알림", answer: "다음 날 한 번만", by: "지난 결정", from: "러닝 모임" },
  { id: "store", ask: "저장하는 곳", answer: "", by: "조사", from: "코드에서 확인", due: [6, "예약 기록에 이어 붙임"] },
  { id: "abuse", ask: "나쁜 글", answer: "", by: "조사", from: "비슷한 서비스 8곳", due: [8, "신고가 오면 가리고 운영자가 봄"] },
  { id: "place", ask: "보이는 곳", answer: "", by: "나", from: "" },
];
const chunk = (id: string, title: string, needs: readonly string[], keeps: readonly string[]): Chunk => ({ id, title, needs, keeps, state: "wait", beat: 0, left: 0 });
const CHUNKS: readonly Chunk[] = [
  chunk("store", "후기를 저장한다", [], ["who", "store", "erase"]),
  chunk("write", "후기를 쓰는 화면과 알림", ["store"], ["who", "star", "nudge"]),
  chunk("show", "후기를 보여 준다", ["store"], ["place"]),
  chunk("photo", "사진을 올린다", ["write"], ["photo"]),
  chunk("abuse", "신고하고 가린다", ["show"], ["abuse", "erase"]),
];
export const answerTo = (world: World, id: string) => world.decisions.find((each) => each.id === id)?.answer ?? "";
/** Akra 가 dot 방에 던지는 말이다. 결정에서 온 값은 던질 때의 결정에서 읽는다. 사람이 쓰는 말과 같고, 결과의 모양을 요구하지 않는다. */
const ASK: Readonly<Record<string, string | ((world: World) => string)>> = {
  store: "말랭이 체험에 후기를 저장하는 부분만 만들어 PR 로 올려 주세요. 예약 기록에 이어 붙이고, 체험을 마친 사람만 씁니다.",
  write: "#41 합쳤습니다. 다음은 후기를 쓰는 화면과, 다음 날 한 번 보내는 알림입니다. 별점은 넣지 않습니다.",
  show: (world) => `후기를 ${answerTo(world, "place")}에 보여 주는 부분도 부탁합니다. 앞의 것과 따로 PR 하나로 해 주세요.`,
  photo: (world) => `이제 후기에 사진을 ${answerTo(world, "photo")} 올리게 해 주세요.`,
  unphoto: "후기에 올리는 사진은 빼기로 했습니다. #44 를 되돌리는 PR 을 올려 주세요.",
  abuse: "마지막으로, 신고가 오면 후기를 가리고 운영자가 보게 해 주세요.",
};
interface Beat {
  readonly after: number;
  readonly state: ChunkState;
  readonly note?: string;
  readonly room?: readonly RoomLine[];
}
const dot = (text: string): RoomLine => ({ who: "dot", text });
const akra = (text: string): RoomLine => ({ who: "akra", text });
/** 던진 뒤에 생기는 일이다. dot 은 잘하기도, 틀리기도, 말만 하기도, 답이 없기도 하다. `note` 만 사용자에게 보인다. */
const SCRIPT: Readonly<Record<string, readonly Beat[]>> = {
  store: [
    { after: 2, state: "building", room: [dot("네, 해 볼게요")] },
    { after: 3, state: "looking", room: [dot("올렸어요! PR #41")] },
    { after: 2, state: "done", note: "PR #41" },
  ],
  write: [
    { after: 3, state: "looking", room: [dot("다 됐어요 👍")] },
    { after: 2, state: "again", note: "예약을 취소한 사람도 쓸 수 있어서 고칩니다", room: [akra("#42 봤습니다. 예약을 취소한 사람도 쓸 수 있습니다. 체험을 마친 사람만 쓰게 고쳐 주세요.")] },
    { after: 4, state: "looking" },
    { after: 2, state: "done", note: "PR #42" },
  ],
  show: [
    { after: 4, state: "building", room: [akra("후기를 보여 주는 부분은 어디까지 되었나요?")] },
    { after: 4, state: "building", room: [akra("후기를 보여 주는 부분은 다른 곳에 맡기겠습니다. 하지 않으셔도 됩니다.")] },
    { after: 4, state: "looking" },
    { after: 2, state: "done", note: "PR #43" },
  ],
  photo: [
    { after: 4, state: "looking", room: [dot("사진도 됩니다. #44")] },
    { after: 2, state: "done", note: "PR #44" },
  ],
  unphoto: [
    { after: 3, state: "looking", room: [dot("되돌렸어요. #46")] },
    { after: 2, state: "done", note: "PR #46" },
  ],
  abuse: [
    { after: 3, state: "looking", room: [dot("신고 기능 끝냈습니다!")] },
    { after: 2, state: "building", room: [akra("저장소에 PR 이 보이지 않습니다. PR 로 올려 주세요.")] },
    { after: 3, state: "looking", room: [dot("앗, 지금 올렸어요. #45")] },
    { after: 2, state: "done", note: "PR #45" },
  ],
};

export const open = (world: World) => world.decisions.filter((each) => !each.answer);
export const needsMe = (world: World) => open(world).some((each) => each.by === "나");
const alive = (world: World) => world.chunks.filter((each) => each.state !== "dropped");
export const finished = (world: World) => alive(world).filter((each) => each.state === "done").length;
export const busy = (each: Chunk) => !["wait", "done", "dropped"].includes(each.state);

export function nextLine(world: World): string | null {
  if (!world.goal) return "말랭이 체험에 후기 기능을 기획하고 구현해 줘";
  if (!world.chunks.length || world.final === 0) return null;
  const photo = world.decisions.find((each) => each.id === "photo");
  if (!photo?.changed && finished(world) >= 1) return "아, 사진은 빼자";
  return "지금 어디까지 됐어?";
}

export function say(world: World, text: string): World {
  const heard: World = { ...world, said: [...world.said, { who: "me", text }] };
  if (!world.goal) return speak({ ...heard, goal: "체험한 사람이 후기를 남길 수 있다", desk: { bot: "기획 봇", doing: "지난 결정을 보며 정할 것을 정리하고 있습니다", left: 3 } }, "기획부터 하겠습니다. 꼭 정하실 것만 여쭙겠습니다.");
  if (/사진/.test(text) && /빼|없|넣지/.test(text)) return setPhoto(heard, "받지 않음");
  if (/사진/.test(text) && /넣|다시/.test(text)) return setPhoto(heard, "3장까지");
  const working = world.chunks.filter(busy).map((each) => `"${each.title}"`).join(", ");
  if (!world.chunks.length) return speak(heard, world.desk ? "아직 만들지 않습니다. 기획하고 있습니다." : `아직 만들지 않습니다. 정할 것이 ${open(world).length}개 남았습니다.`);
  return speak(heard, world.final === 0 ? "모두 끝났습니다." : `조각 ${alive(world).length}개 가운데 ${finished(world)}개가 끝났습니다. 지금은 ${working || "다음 조각"} 차례입니다.`);
}

const withPhoto = (decisions: readonly Decision[], answer: World["photo"]) => (answer ? decisions.map((each) => (each.id === "photo" ? { ...each, answer, by: "나" as const, from: "방금 하신 말", changed: true } : each)) : decisions);

/** 결정 하나가 바뀐다. 그 결정에 기댄 조각만 고친다. 이미 합친 것은 지우지 않고 되돌리는 조각을 더한다. */
function setPhoto(world: World, photo: NonNullable<World["photo"]>): World {
  const [on, off] = ["photo", "unphoto"].map((id) => world.chunks.find((each) => each.id === id));
  if (off?.state === "done" && photo === "3장까지") return speak(world, "되돌린 사진을 다시 넣는 일은 이 시안에 없습니다.");
  const next: World = { ...world, photo, decisions: withPhoto(world.decisions, photo) };
  if (!world.chunks.length) return speak(next, photo === "3장까지" ? "사진을 3장까지 받는 것으로 적었습니다." : "사진을 받지 않는 것으로 적었습니다. 만들 때 그대로 지킵니다.");
  const merged = on?.state === "done";
  // 원하는 것이 이미 합친 것과 다를 때만 새로 시킨다. 하던 것은 멈춘다.
  const [add, stop] = photo === "3장까지" ? [merged ? null : chunk("photo", "사진을 올린다", ["write"], ["photo"]), "unphoto"] : [merged ? chunk("unphoto", "사진 올리기를 되돌린다", [], ["photo"]) : null, "photo"];
  const stopped = next.chunks.map((each) => (each.id === stop && each.state !== "done" ? { ...each, state: "dropped" as const, note: "결정이 바뀌어 뺌" } : each));
  const going = add && stopped.some((each) => each.id === add.id && each.state !== "dropped");
  const chunks = add && !going ? [...stopped.filter((each) => each.id !== add.id), add] : stopped;
  const told = world.chunks.some((each) => each.id === stop && busy(each)) ? inRoom(next, "akra", "방금 부탁한 사진 일은 하지 않으셔도 됩니다.") : next;
  return speak({ ...told, chunks, final: add && !going ? null : world.final },
    photo === "3장까지" ? "사진을 다시 넣었습니다. 나머지는 그대로 만듭니다." : merged ? "사진은 이미 합쳤습니다. 되돌리는 조각을 더했습니다. 끝나면 처음부터 다시 확인합니다." : "사진을 뺐습니다. 여기에 기댄 조각은 하나뿐이라 그것만 멈췄습니다. 나머지는 그대로 만듭니다.");
}

export function choose(world: World, place: Place): World {
  if (!needsMe(world)) return world;
  const answer = place === "below" ? "체험 소개 바로 아래" : "따로 모은 페이지";
  return speak({ ...world, said: [...world.said, { who: "me", text: answer }], decisions: world.decisions.map((each) => (each.id === "place" ? { ...each, answer, from: "방금 고름" } : each)) },
    "기획에 적었습니다. 이제 하나씩 만들고 확인하겠습니다. 다음 단계는 제가 알아서 넘어갑니다.");
}

/** 1초가 지난다: 봇이 일하고, 영수증이 오면 Akra 가 다음 봇을 부른다. */
export function tick(world: World): World {
  let next: World = { ...world, clock: world.goal ? world.clock + 1 : world.clock };
  if (next.desk) return next.desk.left > 1 ? { ...next, desk: { ...next.desk, left: next.desk.left - 1 } } : leave(next, next.desk.bot);
  next = { ...next, decisions: next.decisions.map((each) => (each.due && !each.answer && next.clock >= each.due[0] ? { ...each, answer: each.due[1] } : each)) };
  if (next.decisions.length && !open(next).length && !next.chunks.length) return { ...next, desk: { bot: "쪼개기 봇", doing: "만들 순서를 정하고 있습니다", left: 3 } };
  for (const { id } of next.chunks) next = step(next, id);
  next = start(next);
  if (next.chunks.length && next.final === null && alive(next).every((each) => each.state === "done")) return { ...next, final: 3 };
  if (next.final) next = { ...next, final: next.final - 1 };
  if (next.final === 0 && world.final === 1) next = speak(next, `말랭이 체험에 후기 기능이 생겼습니다. PR ${finished(next)}개를 합쳤고, 정한 것 ${next.decisions.length}개를 모두 지킵니다.`, "먼저 알림");
  return next;
}

/** 기획과 쪼개기는 결과가 꼭 돌아와야 하므로 dot 에게 던지지 않는다. */
function leave(world: World, bot: Desk["bot"]): World {
  if (bot === "기획 봇") return speak({ ...world, desk: null, decisions: withPhoto(DECISIONS, world.photo) }, "정할 것 8개 가운데 하나만 정해 주세요. 나머지는 지난 결정과 조사로 채웁니다.");
  return start({ ...world, desk: null, chunks: CHUNKS.filter((each) => each.id !== "photo" || answerTo(world, "photo") !== "받지 않음") });
}

const patch = (world: World, id: string, change: Partial<Chunk>): World => ({ ...world, chunks: world.chunks.map((each) => (each.id === id ? { ...each, ...change } : each)) });

/** 대본의 다음 줄로 간다. Akra 는 본 것만 적는다. */
function step(world: World, id: string): World {
  const now = world.chunks.find((each) => each.id === id)!;
  if (!busy(now)) return world;
  if (now.left > 1) return patch(world, id, { left: now.left - 1 });
  const { state, note, room = [] } = SCRIPT[id]![now.beat]!;
  const moved = patch(world, id, { state, note, beat: now.beat + 1, left: SCRIPT[id]![now.beat + 1]?.after ?? 0 });
  return { ...moved, room: [...moved.room, ...room] };
}

/** 앞의 조각이 끝난 것만 던진다. 함께 도는 것은 둘까지이다. */
function start(world: World): World {
  const done = new Set(world.chunks.filter((each) => each.state === "done").map((each) => each.id));
  const room = 2 - world.chunks.filter(busy).length;
  const ready = world.chunks.filter((each) => each.state === "wait" && each.needs.every((id) => done.has(id))).slice(0, Math.max(0, room));
  return ready.reduce((now, each) => {
    const ask = ASK[each.id]!;
    return inRoom(patch(now, each.id, { state: "building", left: SCRIPT[each.id]![0]!.after }), "akra", typeof ask === "string" ? ask : ask(now));
  }, world);
}

/** 기존 dot 방을 열면 보이는 말이다. Akra 의 말은 사용자의 이름으로 간다. */
export const ROOM = { host: "cloud", dotId: "dot-1", roomId: "room-1" } as const;
let room: readonly RoomLine[] = [];
export function keepRoom(lines: readonly RoomLine[]): void { room = lines; }
export function answerDots(method: string): GatewayAnswer | undefined {
  if (method === "akra/dots/list") return { result: { dots: [{ id: ROOM.dotId, displayName: "Mika", status: "active", kind: "orbit", paused: false, rootThreadId: null, messagingRoomId: ROOM.roomId }] } };
  if (method === "akra/dots/watch") return { result: { watching: true } };
  if (method !== "akra/dots/messages") return undefined;
  const messages = room.map((each, at) => ({ id: `m${at}`, createdAt: new Date(Date.UTC(2026, 11, 29, 1, at)).toISOString(), author: each.who === "dot" ? "Mika" : "나", fromDot: each.who === "dot", text: each.text }));
  return { result: { messages, dotReadAt: null } };
}

export const STAGES = ["start", "plan", "ask", "split", "build", "again", "change", "done"] as const;
export type StageName = (typeof STAGES)[number];

const until = (world: World, stop: (now: World) => boolean): World => { let now = world; for (let second = 0; second < 120 && !stop(now); second += 1) now = tick(now); return now; };
const has = (world: World, id: string, ...states: ChunkState[]) => world.chunks.some((each) => each.id === id && states.includes(each.state));

export function worldAt(stage: string): World {
  const plan = say(EMPTY, nextLine(EMPTY)!);
  const ask = until(plan, needsMe);
  const split = until(choose(until(ask, (now) => open(now).length === 1), "below"), (now) => now.desk !== null);
  const build = until(split, (now) => has(now, "write", "building"));
  const again = until(build, (now) => has(now, "write", "again"));
  const change = say(again, "아, 사진은 빼자");
  const at: Readonly<Record<StageName, World>> = { start: EMPTY, plan, ask, split, build, again, change, done: until(change, (now) => now.final === 0) };
  return at[(STAGES as readonly string[]).includes(stage) ? (stage as StageName) : "start"];
}
