// 오른쪽 한 장에 정해진 칸은 없다. 한 장은 부품의 목록이고, 부품의 이름과 구성은 일마다 다르다 (제품에서는 기획 봇이 정한다).
// 코드가 아는 것은 부품 네 가지를 그리는 법뿐이다. "합침" 같은 상태는 코드가 확인한 사실로 채운다.
import { answerTo, choose, EMPTY, finished, needsMe, nextLine, open, say, STAGES as FEATURE_STAGES, tick, worldAt, type ChunkState, type RoomLine, type Said, type World } from "./core";

export type Tone = "run" | "warn" | "ok" | "off" | "plain";
interface Named { readonly id: string; readonly title?: string; /** 지금 중요하지 않아 접어 둔다. */ readonly folded?: boolean }
export type Block =
  | (Named & { readonly kind: "text"; readonly text: string })
  | (Named & { readonly kind: "list"; readonly items: readonly { readonly text: string; readonly state?: string; readonly tone: Tone; readonly note?: string }[] })
  | (Named & { readonly kind: "facts"; readonly rows: readonly { readonly name: string; readonly value: string; readonly from: string; readonly tone: Tone }[] })
  | (Named & { readonly kind: "table"; readonly columns: readonly string[]; readonly rows: readonly (readonly string[])[] });

/** 화면이 받는 전부이다. 화면은 어떤 일인지 모른다. */
export interface View {
  readonly said: readonly Said[];
  /** 없으면 오른쪽 한 장을 열지 않는다. */
  readonly goal: string | null;
  readonly project: string;
  readonly blocks: readonly Block[];
  readonly ask: { readonly text: string; readonly options: readonly { readonly id: string; readonly label: string; readonly wire?: "below" | "page" }[] } | null;
  readonly next: string | null;
  readonly over: boolean;
  readonly room: readonly RoomLine[];
}

const CHUNK: Record<ChunkState, readonly [state: string, tone: Tone]> = { wait: ["기다림", "plain"], building: ["만드는 중", "run"], looking: ["확인 중", "run"], again: ["고치는 중", "warn"], done: ["합침", "ok"], dropped: ["뺌", "off"] };

/** 기능 만들기: 정하는 동안은 정할 것이, 만드는 동안은 만드는 것이, 끝나면 결과가 앞에 온다. */
function featureBlocks(world: World): readonly Block[] {
  const total = world.chunks.filter((each) => each.state !== "dropped").length;
  const over = world.final === 0;
  const facts: Block = {
    kind: "facts", id: "decisions", title: `정한 것 ${world.decisions.length - open(world).length}/${world.decisions.length}`, folded: total > 0 && !world.decisions.some((each) => each.changed && !over),
    rows: world.decisions.map((each) => ({ name: each.ask, value: each.answer || (each.by === "나" ? "정해 주세요" : "조사 중"), from: each.by === "나" && each.answer ? "내가 정함" : each.from, tone: each.answer ? (each.changed ? "warn" : "plain") : each.by === "나" ? "warn" : "run" })),
  };
  const chunks: Block = {
    kind: "list", id: "chunks", title: `만드는 것 ${finished(world)}/${total}`, folded: over,
    items: world.chunks.map((each) => ({ text: each.title, state: CHUNK[each.state][0], tone: CHUNK[each.state][1], note: each.note })),
  };
  return [
    ...(world.desk ? [{ kind: "text", id: "now", text: world.desk.doing } as const] : []),
    ...(over ? [{ kind: "text", id: "result", title: "이제 되는 것", text: `체험을 마친 사람이 후기를 씁니다. 후기는 ${answerTo(world, "place")}에 보입니다. ${world.chunks.some((each) => each.id === "photo" && each.state === "done") && answerTo(world, "photo") !== "받지 않음" ? `사진은 ${answerTo(world, "photo")} 올립니다. ` : ""}다음 날 한 번 알리고, 신고가 오면 가립니다.` } as const] : []),
    ...(world.final ? [{ kind: "text", id: "final", text: "합친 것을 정한 것과 처음부터 다시 확인하고 있습니다" } as const] : []),
    ...(total ? [chunks] : []),
    ...(world.decisions.length ? [facts] : []),
  ];
}

interface Frame { readonly after: number; readonly say?: string; readonly blocks: readonly Block[]; readonly ask?: View["ask"]; /** 사용자의 말을 기다린다. 이 글을 입력칸에 넣어 둔다. */ readonly wait?: string }
interface Job { readonly line: string; readonly goal: string | null; readonly project: string; readonly frames: readonly Frame[] }

const now = (text: string): Block => ({ kind: "text", id: "now", text });
const PLACES = ["곳", "20명", "한 사람", "서울에서"];
const table = (title: string, columns: readonly string[], ...rows: readonly (readonly string[])[]): Block => ({ kind: "table", id: "places", title, columns, rows });
type Suspect = readonly [state: string, tone: Tone, note?: string];
const suspects = (folded: boolean, ...states: readonly [Suspect, Suspect, Suspect]): Block => ({
  kind: "list", id: "suspects", title: "의심한 곳", folded,
  items: ["단추를 두 번 누름", "결제사의 답이 늦어 다시 보냄", "결제 알림이 두 번 옴"].map((text, at) => ({ text, state: states[at]![0], tone: states[at]![1], note: states[at]![2] })),
});
const CAUSE: Block = { kind: "text", id: "cause", title: "왜 그랬나", text: "결제사의 답이 5초를 넘으면 같은 결제를 한 번 더 보냈습니다. 지난주의 3건이 모두 이 경우입니다." };
const HURT: Block = { kind: "facts", id: "hurt", title: "영향", rows: [{ name: "두 번 결제된 사람", value: "3명", from: "결제 기록", tone: "plain" }, { name: "돌려드릴 돈", value: "84,000원", from: "결제 기록", tone: "warn" }] };
const FOUND = suspects(true, ["아님", "off"], ["맞음", "ok"], ["아님", "off"]);
const fixing = (state: string, tone: Tone, note?: string): Block => ({ kind: "list", id: "fix", title: "고치는 것", items: [{ text: "같은 결제는 한 번만 받는다", state, tone, note }] });

export const JOBS = {
  research: {
    line: "가을 워크숍 장소 좀 알아봐 줘. 20명이고 1박이야", goal: "20명이 1박할 워크숍 장소", project: "가을 워크숍",
    frames: [
      { after: 3, say: "알아보겠습니다. 찾는 대로 오른쪽에 적겠습니다.", blocks: [now("서울에서 세 시간 안쪽을 보고 있습니다")] },
      { after: 4, blocks: [table("지금까지 본 곳", PLACES, ["가평", "됨", "9만 원", "1시간 20분"], ["강릉", "됨", "7만 원", "2시간 40분"])] },
      { after: 0, say: "세 곳이 맞습니다. 가평이 가장 가깝고 강릉이 가장 쌉니다.", wait: "강릉은 빼고, 바비큐 되는지도 봐 줘",
        blocks: [table("맞는 곳", PLACES, ["가평", "됨", "9만 원", "1시간 20분"], ["강릉", "됨", "7만 원", "2시간 40분"], ["양양", "됨", "8만 원", "2시간 10분"]), { kind: "list", id: "unknown", title: "아직 모르는 것", items: [{ text: "양양은 주말 값을 전화로만 알려 줍니다", tone: "warn" }] }] },
      { after: 4, say: "강릉을 뺐습니다. 바비큐를 확인합니다.", blocks: [table("맞는 곳", [...PLACES, "바비큐"], ["가평", "됨", "9만 원", "1시간 20분", "보는 중"], ["양양", "됨", "8만 원", "2시간 10분", "보는 중"])] },
      { after: 0, say: "둘 다 됩니다. 비가 와도 되는 곳은 가평뿐이라 가평을 권합니다.", blocks: [{ kind: "text", id: "pick", title: "권하는 곳", text: "가평. 가장 가깝고, 비가 와도 바비큐를 할 수 있습니다." }, table("맞는 곳", [...PLACES, "바비큐"], ["가평", "됨", "9만 원", "1시간 20분", "됨. 지붕 있음"], ["양양", "됨", "8만 원", "2시간 10분", "됨. 지붕 없음"])] },
    ],
  },
  bug: {
    line: "키캡 결제가 가끔 두 번 된대", goal: "결제는 한 번만 된다", project: "키캡",
    frames: [
      { after: 3, say: "찾아보겠습니다.", blocks: [now("결제 기록에서 같은 일을 찾고 있습니다")] },
      { after: 4, blocks: [suspects(false, ["확인 중", "run"], ["확인 중", "run"], ["기다림", "plain"])] },
      { after: 4, say: "찾았습니다. 지금 고칩니다.", blocks: [CAUSE, fixing("만드는 중", "run"), HURT, FOUND] },
      { after: 0, say: "고쳐서 합쳤습니다. 돈을 돌려드리는 일은 되돌릴 수 없어서 여쭙니다.", ask: { text: "세 분께 84,000원을 돌려드릴까요?", options: [{ id: "yes", label: "돌려드리기" }, { id: "no", label: "제가 직접 하겠습니다" }] },
        blocks: [CAUSE, fixing("합침", "ok", "PR #128"), HURT, FOUND] },
      { after: 0, say: "알겠습니다. 결제가 다시 두 번 되면 바로 알려 드리겠습니다.", blocks: [CAUSE, { ...fixing("합침", "ok", "PR #128"), folded: true }, HURT, FOUND] },
    ],
  },
  quick: { line: "키캡 언제 출시했지?", goal: null, project: "", frames: [{ after: 0, say: "11월 3일입니다. 첫날에 41개가 팔렸습니다.", blocks: [] }] },
} as const satisfies Record<string, Job>;
type JobName = keyof typeof JOBS;

export type State = { readonly job: "feature"; readonly world: World } | { readonly job: JobName; readonly at: number; readonly left: number; readonly said: readonly Said[] };
export const FIRST: State = { job: "feature", world: EMPTY };
export const EXAMPLES: readonly string[] = [nextLine(EMPTY)!, ...Object.values(JOBS).map((each) => each.line)];
const framesOf = (job: JobName): readonly Frame[] => JOBS[job].frames;

function move(job: JobName, at: number, said: readonly Said[]): State {
  const frame = framesOf(job)[at]!;
  return { job, at, left: frame.after, said: frame.say ? [...said, { who: "akra", text: frame.say }] : said };
}

export function view(state: State): View {
  if (state.job === "feature") {
    const { world } = state;
    const ask: View["ask"] = needsMe(world) ? { text: "후기를 어디에 보일까요?", options: [{ id: "below", label: "체험 소개 바로 아래", wire: "below" }, { id: "page", label: "따로 모은 페이지", wire: "page" }] } : null;
    return { said: world.said, goal: world.goal, project: "말랭이 체험", blocks: featureBlocks(world), ask, next: nextLine(world), over: world.final === 0, room: world.room };
  }
  const { goal, project } = JOBS[state.job];
  const frame = framesOf(state.job)[state.at]!;
  return { said: state.said, goal, project, blocks: frame.blocks, ask: frame.ask ?? null, next: frame.wait ?? null, over: state.at === framesOf(state.job).length - 1, room: [] };
}

export function tell(state: State, text: string): State {
  if (state.job === "feature") {
    const other = (Object.keys(JOBS) as JobName[]).find((name) => JOBS[name].line === text);
    return !state.world.goal && other ? move(other, 0, [{ who: "me", text }]) : { job: "feature", world: say(state.world, text) };
  }
  const said: readonly Said[] = [...state.said, { who: "me", text }];
  return framesOf(state.job)[state.at]!.wait ? move(state.job, state.at + 1, said) : { ...state, said };
}

export function pick(state: State, id: string): State {
  if (state.job === "feature") return { job: "feature", world: choose(state.world, id === "page" ? "page" : "below") };
  const option = framesOf(state.job)[state.at]!.ask?.options.find((each) => each.id === id);
  return option ? move(state.job, state.at + 1, [...state.said, { who: "me", text: option.label }]) : state;
}

export function pass(state: State): State {
  if (state.job === "feature") return { job: "feature", world: tick(state.world) };
  if (!state.left) return state;
  return state.left > 1 ? { ...state, left: state.left - 1 } : move(state.job, state.at + 1, state.said);
}

export const STAGES = [...FEATURE_STAGES, "research", "column", "bug", "quick", "engines"] as const;
export type StageName = (typeof STAGES)[number];

export function stateAt(stage: string): State {
  if ((FEATURE_STAGES as readonly string[]).includes(stage)) return { job: "feature", world: worldAt(stage) };
  const name = stage === "column" ? "research" : stage;
  if (!(name in JOBS)) return FIRST;
  const run = (from: State): State => { let state = from; for (let second = 0; second < 30; second += 1) state = pass(state); return state; };
  const waiting = run(tell(FIRST, JOBS[name as JobName].line));
  return stage === "column" ? run(tell(waiting, view(waiting).next!)) : waiting;
}
