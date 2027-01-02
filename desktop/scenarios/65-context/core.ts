// plan 65 의 core 값 층이다 (plan 44 §5.2). 맥락은 프로젝트마다 한 곳에 있고 봇의 것이 아니다. 봇은 부를 때 프로젝트와 역할로
// 만들고, 맥락의 조각을 빌려 일하고, 알게 된 것을 돌려준 뒤에 사라진다.
// 모두 지어낸 값이다. 모델도 Gateway 도 부르지 않는다. 시간은 `tick` 이 1초씩 옮기는 순수 함수이다: 그림이 늘 같다.
import type { GatewayAnswer } from "../../src/renderer/scenario/scenarioBridge";

export type ProjectId = "keycap" | "mallang" | "lunch";
/** `locked` 프로젝트의 맥락은 다른 프로젝트의 봇에게 저절로 빌려주지 않는다. */
export const PROJECTS: Readonly<Record<ProjectId, { readonly name: string; readonly talks: number; readonly locked?: boolean }>> = {
  keycap: { name: "키캡", talks: 63 },
  mallang: { name: "말랭이 체험", talks: 18 },
  lunch: { name: "회사 급식 알리미", talks: 41, locked: true },
};
export const PROJECT_COUNT = 214;

export interface Piece {
  readonly id: string;
  readonly project: ProjectId;
  readonly kind: "결정" | "사실" | "방법" | "상태";
  readonly text: string;
  /** 원본의 자리이다. 조각만 믿지 않고 원본을 열 수 있다. */
  readonly from: string;
  /** 다시 확인해야 하는 상태이다. */
  readonly old?: boolean;
  /** 이 시안에서 새로 들어온 시각이다. */
  readonly at?: number;
}
/** 역할은 도구와 권한을 정한다. 프로젝트는 빌릴 맥락을 정한다. */
export type Role = "탐색" | "개발" | "리서치";
export interface Bot {
  readonly id: string;
  readonly project: ProjectId;
  readonly role: Role;
  readonly engine: "dot" | "Codex";
  readonly what: string;
  /** 빌린 때의 조각이다. 다른 프로젝트의 조각도 빌린다. */
  readonly borrowed: readonly Piece[];
  readonly total: number;
  readonly left: number;
  /** `abandoned` 는 멈추라고 했지만 멈춤을 확인할 수 없는 봇이다. 결과가 와도 쓰지 않는다. */
  readonly state: "working" | "checking" | "returned" | "abandoned";
}
export interface Want { readonly id: string; readonly project: ProjectId; readonly text: string; readonly state: "working" | "true"; readonly note?: string }
export interface Said {
  readonly who: "me" | "akra";
  readonly text: string;
  readonly tag?: string;
  /** 이 답을 할 때 읽은 조각이다. 뒤에 맥락이 바뀌어도 그대로 둔다. */
  readonly used?: readonly Piece[];
}
/** 사람만 정할 수 있는 것이다. 답하지 않아도 다른 말을 할 수 있다. */
export interface Ask { readonly text: string; readonly options: readonly { readonly id: ChoiceId; readonly label: string }[] }
export type ChoiceId = "lend" | "keep" | "toKeycap" | "toMallang";
export interface World {
  readonly clock: number;
  readonly said: readonly Said[];
  /** 지금 이야기하는 프로젝트이다. 사람이 고르지 않아도 말을 따라간다. */
  readonly focus: ProjectId | null;
  /** 이 대화에서 말한 프로젝트이다. 먼저 말한 것부터이다. */
  readonly opened: readonly ProjectId[];
  readonly ask: Ask | null;
  readonly pieces: readonly Piece[];
  readonly bots: readonly Bot[];
  readonly wants: readonly Want[];
  /** 일을 마치고 사라진 봇의 수이다. */
  readonly gone: number;
  readonly done: readonly string[];
}

const EMPTY: World = {
  clock: 0, said: [], focus: null, opened: [], ask: null, bots: [], gone: 0, done: [],
  wants: [{ id: "engrave", project: "keycap", text: "각인이 1년 써도 지워지지 않는다", state: "true", note: "마모 시험 통과" }],
  pieces: [
    { id: "k-engrave", project: "keycap", kind: "결정", text: "각인은 염료 승화로 한다. 레이저는 PBT 표면이 녹아 번졌다", from: "7월 3일 Codex 대화" },
    { id: "k-pay", project: "keycap", kind: "방법", text: "주문서를 먼저 저장하고, 결제가 끝나면 확정한다", from: "PR #41" },
    { id: "k-cut", project: "keycap", kind: "사실", text: "결제가 끊기면 10분 뒤에 주문서를 지운다", from: "9월 20일 Codex 대화" },
    { id: "k-color", project: "keycap", kind: "결정", text: "색은 이름과 견본을 함께 보인다", from: "11월 2일 Claude 대화" },
    { id: "k-test", project: "keycap", kind: "방법", text: "화면 시험은 shop 폴더에서 돌린다", from: "AGENTS.md" },
    { id: "k-page", project: "keycap", kind: "상태", text: "상품 페이지 PR #57 은 검토 중", from: "사흘 전에 확인", old: true },
    { id: "m-now", project: "mallang", kind: "상태", text: "예약 페이지까지 됨. 결제는 없음", from: "12월 21일 Codex 대화" },
    { id: "m-size", project: "mallang", kind: "결정", text: "한 번에 8명까지 받는다", from: "12월 14일 Codex 대화" },
    { id: "m-change", project: "mallang", kind: "사실", text: "예약은 하루 전까지 바꿀 수 있다", from: "예약 안내 문서" },
    { id: "l-push", project: "lunch", kind: "방법", text: "알림은 하루 전 저녁 7시에 한 번만 보낸다", from: "PR #203" },
  ],
};

export const pieceOf = (world: World, id: string) => world.pieces.find((each) => each.id === id);
export const nameOf = (project: ProjectId) => PROJECTS[project].name;
/** 봇의 이름이다. 저장된 봇이 아니라 두 축을 붙인 것이다. */
export const botName = ({ project, role }: Bot) => `${nameOf(project)} ${role} 봇`;

const piecesOf = (world: World, ids: readonly string[]) => ids.flatMap((id) => pieceOf(world, id) ?? []);
const speak = (world: World, text: string, { used, tag }: { used?: readonly string[]; tag?: string } = {}): World =>
  ({ ...world, said: [...world.said, { who: "akra", text, ...(tag ? { tag } : {}), ...(used ? { used: piecesOf(world, used) } : {}) }] });
const keep = (world: World, piece: Piece): World => ({ ...world, pieces: [...world.pieces.filter((each) => each.id !== piece.id), { ...piece, at: world.clock }] });
const call = (world: World, id: string, project: ProjectId, role: Role, engine: Bot["engine"], what: string, total: number, borrowed: readonly string[]): World =>
  ({ ...world, bots: [...world.bots, { id, project, role, engine, what, total, left: total, borrowed: piecesOf(world, borrowed), state: "working" }] });
const addWant = (world: World, each: Want): World => ({ ...world, wants: [...world.wants, each] });
const kept = (world: World, id: string, note: string): World => ({ ...world, wants: world.wants.map((each) => (each.id === id ? { ...each, state: "true", note } : each)) });

const focusOn = (world: World, project: ProjectId): World => ({ ...world, focus: project, opened: world.opened.includes(project) ? world.opened : [...world.opened, project] });
const settled = (world: World, count: number) => world.gone >= count && !world.ask;

interface Line { readonly text: string; readonly project?: ProjectId; when?(world: World): boolean; apply(world: World): World }
/** 준비된 말이다. 이름을 말하지 않아도 Akra 가 프로젝트를 찾는다. */
const LINES: Readonly<Record<string, Line>> = {
  keycap: {
    text: "키캡 프로젝트 어떻게 되었어?", project: "keycap",
    apply: (w) => call(speak(w, "각인 방식은 정했고 결제도 됩니다. 상품 페이지 PR 은 사흘 전에 검토 중이었습니다. 사흘 전 것이라 지금 다시 보고 있습니다.", { used: ["k-engrave", "k-pay", "k-page"] }),
      "look", "keycap", "탐색", "Codex", "상품 페이지 PR 의 지금 상태 보기", 4, ["k-page", "k-test"]),
  },
  mallang: {
    text: "말랭이 체험은?", project: "mallang",
    apply: (w) => speak(w, "예약 페이지까지 됐습니다. 결제가 없어서 아직 돈을 받을 수 없습니다.", { used: ["m-now", "m-size"] }),
  },
  pay: {
    text: "결제는 키캡에서 쓴 방식 그대로 해 줘", project: "mallang",
    apply: (w) => call(speak(addWant(w, { id: "pay", project: "mallang", text: "체험을 예약하고 바로 결제할 수 있다", state: "working" }), "말랭이 체험에 키캡의 결제 방식을 빌려 시작했습니다.", { used: ["k-pay", "k-cut", "m-now"] }),
      "paydev", "mallang", "개발", "Codex", "예약 뒤에 결제 붙이기", 13, ["k-pay", "k-cut", "m-now", "m-size"]),
  },
  price: {
    text: "비슷한 체험은 얼마 받아?", project: "mallang",
    apply: (w) => call(speak(w, "맥락에 없습니다. 리서치 봇이 찾고 있습니다."), "market", "mallang", "리서치", "dot", "비슷한 체험의 가격 조사", 7, ["m-size"]),
  },
  why: {
    text: "키캡 각인은 왜 레이저로 안 했더라?", project: "keycap",
    apply: (w) => speak(w, "레이저로 하면 PBT 표면이 녹아 번졌습니다. 7월 3일에 염료 승화로 정했습니다.", { used: ["k-engrave"], tag: "그때 일한 봇은 없지만 맥락은 남아 있음" }),
  },
  fix: {
    text: "색상표 깨지는 거 고쳐 줘", project: "keycap", when: (w) => pieceOf(w, "k-page")?.old !== true,
    apply: (w) => call(speak(addWant(w, { id: "color", project: "keycap", text: "휴대전화에서도 색을 고를 수 있다", state: "working" }), "키캡 이야기로 알아들었습니다. 개발 봇이 고치고 있습니다.", { used: ["k-page", "k-color", "k-test"] }),
      "colordev", "keycap", "개발", "Codex", "휴대전화의 색상표 고치기", 6, ["k-page", "k-color", "k-test"]),
  },
  won: {
    text: "3만 원으로 하자", project: "mallang", when: (w) => pieceOf(w, "m-market") !== undefined,
    apply: (w) => {
      const decided = keep(w, { id: "m-won", project: "mallang", kind: "결정", text: "체험비는 1인 3만 원", from: "방금 하신 말" });
      if (!decided.bots.some((each) => each.id === "paydev" && each.state === "working"))
        return call(speak(decided, "말랭이 체험비로 적었습니다. 결제에도 넣고 있습니다."), "wondev", "mallang", "개발", "Codex", "결제에 3만 원 넣기", 3, ["m-won", "m-now"]);
      return speak({ ...decided, bots: decided.bots.map((each) => (each.id === "paydev" ? { ...each, borrowed: [...each.borrowed, ...piecesOf(decided, ["m-won"])] } : each)) }, "말랭이 체험비로 적었습니다. 하던 결제 일에도 바로 넣었습니다.");
    },
  },
  push: {
    text: "급식 알리미의 알림 방식을 말랭이에도 써 줘", project: "mallang", when: (w) => settled(w, 4),
    apply: (w) => ({ ...speak(w, "회사 급식 알리미는 잠긴 프로젝트입니다. 정해 주시면 시작합니다.", { tag: "정할 것" }),
      ask: { text: "회사 급식 알리미의 맥락 1조각을 말랭이 체험에 빌려줄까요?", options: [{ id: "lend", label: "이번만 빌려주기" }, { id: "keep", label: "빌려주지 않기" }] } }),
  },
  bigger: {
    text: "버튼 글자 좀 키워 줘", when: (w) => w.done.includes("push") && !w.ask,
    apply: (w) => ({ ...speak(w, "두 프로젝트에 버튼이 있습니다. 어느 쪽인지 알려 주세요.", { tag: "정할 것" }),
      ask: { text: "어느 프로젝트의 버튼인가요?", options: [{ id: "toKeycap", label: "키캡" }, { id: "toMallang", label: "말랭이 체험" }] } }),
  },
  jeju: {
    text: "제주 쪽 체험 가격도 알아봐", project: "mallang", when: (w) => w.done.includes("bigger") && !w.ask,
    apply: (w) => call(speak(w, "리서치 봇이 찾고 있습니다."), "jejubot", "mallang", "리서치", "dot", "제주의 비슷한 체험 가격 조사", 8, ["m-market", "m-size"]),
  },
  stop: {
    text: "아니다, 제주는 그만", project: "mallang", when: (w) => w.bots.some((each) => each.id === "jejubot" && each.state === "working"),
    apply: (w) => speak({ ...w, bots: w.bots.map((each) => (each.id === "jejubot" ? { ...each, state: "abandoned" } : each)) }, "그만두라고 했습니다. dot 은 멈춤을 확인할 수 없어서, 결과가 와도 버립니다."),
  },
};

/** 사람이 단추로 정한다. */
const CHOICES: Readonly<Record<ChoiceId, (world: World) => World>> = {
  lend: (w) => call(speak(w, "이번 일에만 빌려줍니다. 잠금은 그대로입니다."), "pushdev", "mallang", "개발", "Codex", "예약 전날 알림 보내기", 6, ["l-push", "m-change"]),
  keep: (w) => speak(w, "빌려주지 않습니다. 말랭이 체험의 맥락만으로 다시 할까요?"),
  toKeycap: (w) => call(speak(focusOn(w, "keycap"), "키캡 버튼을 키우고 있습니다."), "bigdev", "keycap", "개발", "Codex", "버튼 글자 키우기", 5, ["k-color", "k-test"]),
  toMallang: (w) => call(speak(focusOn(w, "mallang"), "말랭이 체험 버튼을 키우고 있습니다."), "bigdev", "mallang", "개발", "Codex", "버튼 글자 키우기", 5, ["m-now"]),
};
export function choose(world: World, id: ChoiceId): World {
  const picked = world.ask?.options.find((each) => each.id === id);
  if (!picked) return world;
  return CHOICES[id]({ ...world, ask: null, said: [...world.said, { who: "me", text: picked.label }] });
}

/** 봇이 돌려주는 것이다. 맥락이 바뀌고, 필요하면 Akra 가 먼저 말한다. */
const RETURNS: Readonly<Record<string, (world: World) => World>> = {
  look: (w) => speak(keep(w, { id: "k-page", project: "keycap", kind: "상태", text: "상품 페이지 PR #57 은 머지됨. 휴대전화에서 색상표가 깨짐", from: "탐색 봇이 방금 확인" }),
    "키캡 상품 페이지는 어제 머지되었습니다. 그런데 휴대전화에서 색상표가 깨집니다.", { tag: "먼저 알림", used: ["k-page"] }),
  market: (w) => speak(keep(w, { id: "m-market", project: "mallang", kind: "사실", text: "비슷한 체험 12곳은 1인 2만 5천–4만 원", from: "리서치 봇, 출처 12개" }),
    "비슷한 체험 12곳은 1인 2만 5천 원에서 4만 원입니다. 얼마로 할까요?", { tag: "먼저 알림", used: ["m-market"] }),
  colordev: (w) => speak(kept(keep(w, { id: "k-page", project: "keycap", kind: "상태", text: "상품 페이지 색상표 고침", from: "PR #58" }), "color", "휴대전화 크기 3가지에서 확인"),
    "키캡 색상표를 고쳤습니다. 휴대전화 크기 3가지에서 확인했습니다.", { tag: "먼저 알림" }),
  paydev: (w) => speak(kept(keep(w, { id: "m-now", project: "mallang", kind: "상태", text: "예약과 결제가 됨", from: "PR #12" }), "pay", "시험 결제 1건 확인"),
    "말랭이 체험에서 결제가 됩니다. 시험 결제로 확인했습니다.", { tag: "먼저 알림" }),
  jejubot: (w) => speak(keep(w, { id: "m-jeju", project: "mallang", kind: "사실", text: "제주의 비슷한 체험 5곳은 1인 3만–4만 5천 원", from: "리서치 봇, 출처 5개" }),
    "제주의 비슷한 체험 5곳은 1인 3만 원에서 4만 5천 원입니다.", { tag: "먼저 알림", used: ["m-jeju"] }),
  pushdev: (w) => speak(keep(w, { id: "m-push", project: "mallang", kind: "방법", text: "예약 전날 저녁 7시에 알림을 한 번 보낸다", from: "PR #13" }), "말랭이 체험이 예약 전날 알림을 보냅니다. 시험 알림으로 확인했습니다.", { tag: "먼저 알림" }),
  bigdev: (w) => speak(w, "버튼 글자를 키웠습니다. 화면으로 확인했습니다.", { tag: "먼저 알림" }),
  wondev: (w) => speak(w, "말랭이 결제에 3만 원을 넣었습니다.", { tag: "먼저 알림" }),
};

export function nextLine(world: World): string | null {
  const open = Object.entries(LINES).find(([id, line]) => !world.done.includes(id) && (line.when?.(world) ?? true));
  return open ? open[1].text : null;
}

/** 두 글자씩 겹치는 수로 조각을 찾는다. 모델을 부르지 않는 검색의 본보기이다. 잠긴 프로젝트는 찾기 전에 뺀다 (D1 §7). */
export function find({ pieces, focus }: World, text: string): readonly Piece[] {
  const pairs = (value: string) => { const letters = value.replace(/[\s.,?!]/g, ""); return new Set(Array.from({ length: Math.max(letters.length - 1, 0) }, (_, at) => letters.slice(at, at + 2))); };
  const wanted = pairs(text);
  return pieces.filter(({ project }) => !PROJECTS[project].locked || project === focus).map((piece) => ({ piece, score: [...pairs(`${nameOf(piece.project)} ${piece.text}`)].filter((pair) => wanted.has(pair)).length }))
    .filter(({ score }) => score > 0).sort((a, b) => b.score - a.score).slice(0, 2).map(({ piece }) => piece);
}

/** 사람이 말한다. 봇을 기다리지 않는다. 준비된 말이 아니면 맥락에서 찾은 조각을 그대로 보인다. */
export function say(world: World, text: string): World {
  const heard: World = { ...world, said: [...world.said, { who: "me", text }] };
  const line = Object.entries(LINES).find(([id, each]) => each.text === text && !world.done.includes(id) && (each.when?.(world) ?? true));
  if (line) return line[1].apply({ ...(line[1].project ? focusOn(heard, line[1].project) : heard), done: [...world.done, line[0]] });
  const found = find(world, text);
  if (!found.length) return speak(heard, "맥락에 없습니다. 잠긴 프로젝트는 보지 않았습니다. 실제로는 여기서 탐색 봇을 부릅니다. 시안은 준비된 말만 끝까지 따라갑니다.");
  return speak(focusOn(heard, found[0]!.project), found.map((each) => each.text).join(". ") + ".", { used: found.map((each) => each.id), tag: "맥락에서 찾은 조각" });
}

const leaving = ({ state, left }: Bot) => (state === "returned" || state === "abandoned") && left <= 1;
/** 1초가 지난다: 일한다, Akra 가 확인한다, 돌려준다, 사라진다. */
export function tick(world: World): World {
  let next: World = { ...world, clock: world.clock + 1, gone: world.gone + world.bots.filter((each) => leaving(each)).length,
    bots: world.bots.filter((each) => !leaving(each)).map((each) => ({ ...each, left: each.left - 1 })) };
  for (const { id, role, state, left } of next.bots) {
    if (left > 0) continue;
    const checks = state === "working" && role === "개발";
    next = { ...next, bots: next.bots.map((each) => (each.id !== id ? each : { ...each, state: checks ? "checking" : "returned", left: 2 })) };
    if (!checks && state !== "returned") next = RETURNS[id]!(next);
  }
  return next;
}

/** 읽은 글자 수로 어림한 값이다. 실제 토큰은 V0 에서 잰다. */
export const tokens = (pieces: readonly Piece[]) => pieces.reduce((sum, each) => sum + each.text.length + 20, 0);

export const STAGES = ["start", "ask", "borrow", "recall", "settle", "rest", "locked", "unsure", "stopped"] as const;
export type StageName = (typeof STAGES)[number];
const pour = (world: World, count: number): World => { let next = world; for (let at = 0; at < count; at += 1) { const line = nextLine(next); if (line) next = say(next, line); } return next; };
const pass = (world: World, seconds: number): World => { let next = world; for (let at = 0; at < seconds; at += 1) next = tick(next); return next; };
export function worldAt(stage: string): World {
  const ask = pour(EMPTY, 1);
  const borrow = pass(pour(ask, 3), 1);
  const recall = pour(borrow, 1);
  const settle = pass(pour(pass(pour(pass(recall, 4), 1), 3), 1), 1);
  const rest = pass(settle, 20);
  const locked = pour(rest, 1);
  const unsure = pour(pass(choose(locked, "lend"), 2), 1);
  const stopped = pour(pour(choose(unsure, "toKeycap"), 1), 1);
  const at: Readonly<Record<StageName, World>> = { start: EMPTY, ask, borrow, recall, settle, rest, locked, unsure, stopped };
  return at[stage as StageName] ?? EMPTY;
}

export const WORKSPACE = "/work/example-app";
export function answer(): GatewayAnswer | undefined { return undefined; }
