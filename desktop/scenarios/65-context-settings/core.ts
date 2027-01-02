// Plan 65 D1 §3, §5, §7, §10. 지어낸 프로젝트와 대화 수만 쓴다. 한 페이지를 벗어나면 초기화된다.
import type { GatewayAnswer } from "../../src/renderer/scenario/scenarioBridge";

const GROUPS = ["달여울", "솔구름", "봄우물", "별고래", "파란숲", "마루별", "새벽섬", "나무달", "모래빛", "다람뜰", "노을길", "돌담새", "꽃바다", "연두집", "유리산"];
const NAMES = ["그림 일기", "산책 지도", "가계부", "꽃집 예약", "독서 모임", "분실물 찾기", "소리 수집", "공방 달력", "주말 시장", "작업 노트",
  "배달 수첩", "도서관", "장보기", "정산 도우미", "공연 안내", "식물 사전", "우편함", "기차 여행", "사진관", "별자리 지도"];

export interface Project { id: number; name: string; talks: number }
const PROJECTS: Project[] = GROUPS.flatMap((group, index) => NAMES.map((name, at) => {
  const id = index * NAMES.length + at;
  return { id, name: `${group} ${name}`, talks: (id + 3) % 5 + 1 };
}));

export type Phase = "off" | "setup" | "reading" | "paused" | "failed" | "done" | "cleared";
export interface State {
  phase: Phase;
  projects: Project[];
  locked: Set<number>;
  read: number;
  failed: number;
  notice: string;
}

export const total = (projects: Project[]) => projects.reduce((sum, project) => sum + project.talks, 0);
const initial: State = { phase: "off", projects: PROJECTS, locked: new Set(), read: 0, failed: 0, notice: "" };

// 앞에서부터 읽는다. 맨 끝 프로젝트의 대화 3개는 첫 시도에서만 열리지 않는다.
const last = PROJECTS.at(-1)!;
export function advance(state: State): State {
  if (state.phase !== "reading") return state;
  const count = total(state.projects);
  const failed = state.failed || !state.projects.includes(last) ? 0 : last.talks;
  const read = Math.min(count - failed, state.read + 90);
  if (read < count - failed) return { ...state, read };
  return { ...state, read, failed, phase: failed ? "failed" : "done" };
}

export function toggle(locked: Set<number>, projects: Project[]): Set<number> {
  const next = new Set(locked);
  const unlock = projects.every(({ id }) => locked.has(id));
  for (const { id } of projects) {
    if (unlock) next.delete(id);
    else next.add(id);
  }
  return next;
}

export function forget(state: State, project: Project): State {
  const locked = new Set(state.locked);
  locked.delete(project.id);
  const projects = state.projects.filter(({ id }) => id !== project.id);
  const before = total(state.projects.slice(0, state.projects.indexOf(project)));
  const removed = Math.max(0, Math.min(state.read - before, project.talks));
  const read = state.read - removed;
  const failed = project.id === last.id ? 0 : state.failed;
  const complete = !projects.length || (read === total(projects) && state.phase !== "cleared");
  return { projects, locked, read, failed, phase: complete ? "done" : state.phase,
    notice: `‘${project.name}’의 맥락을 지웠어요. 이 대화는 다시 읽지 않아요.` };
}

export function stateAt(stage: string): State {
  const enabled: State = { ...initial, locked: new Set([0, 2]), phase: "done", read: total(PROJECTS) };
  switch (stage) {
    case "처음":
    case "고르기": return initial;
    case "읽는중": return { ...enabled, phase: "reading", read: 360 };
    case "멈춤": return { ...enabled, phase: "paused", read: 360 };
    case "실패": return advance({ ...enabled, phase: "reading", read: 810 });
    default: return enabled;
  }
}

// 설정 창과 그 뒤의 작업 폴더가 묻는 값이다. 실제 연결은 없다.
export function answer(method: string): GatewayAnswer | undefined {
  if (method === "akra/engines/read") return { error: { code: -32601, message: "이 시안에서는 지원하지 않아요." } };
  if (method === "model/list") return { result: { data: [], nextCursor: null } };
  if (method === "config/read") return { result: { config: {}, origins: {}, layers: [] } };
  return undefined;
}
