// 모든 저장소의 확인 항목을 한 곳에 모아 읽는다 (plan 53). 현황판, 사이드바의 배지와 상태 묶음, 홈, 다음 할 일 단축키가 같은 값을 쓴다.
// 연결된 저장소의 항목은 커널이 알릴 때마다 옮겨 적는다. 다른 저장소는 이미 켜진 커널에서만 읽는다: 연결을 바꾸거나 커널을 켜지 않는다.
import { useEffect, useMemo, useState } from "react";
import { create } from "zustand";
import { useDesktopStore, type WorkspaceFolder } from "../session/desktopStore";
import { useGoalFeed } from "../session/goalFeed";
import { currentPcThreads, usePcThreads } from "../sidebar/pcThreads";
import { allThreads, threadMark } from "../sidebar/threadStatus";
import type { GatewayRequest } from "../work/notionHub";
import type { AttentionItem } from "../../shared/kernel-protocol/generated";
import { isAttentionPreferenceEvent, readAttentionPreference } from "./attentionPreferences";
import { fleetDemands, type FleetDemand, type RepositoryItems } from "./fleetDemands";
import { KERNEL_METHOD, type FleetAttention } from "./protocol";

/** 다른 저장소는 바뀐 것을 알리지 않는다. 창이 보이는 동안 이 간격으로 다시 읽는다. */
export const FLEET_READ_MS = 60_000;

interface Feed {
  /** 값이 없으면 아직 읽지 않았고, null 이면 커널이 답하지 않았다. `kernel` 이 null 이면 커널이 있었던 적이 없어서 할 일도 없다. */
  reads: ReadonlyMap<string, FleetAttention | null>;
  /** 처음 읽거나 사용자가 시킨 읽기이다. 정해진 간격의 읽기는 알리지 않는다. */
  reading: boolean;
  /** 고정이나 미루기가 바뀌면 커진다. */
  preferences: number;
}
const initial: Feed = { reads: new Map(), reading: false, preferences: 0 };
export const useFleetFeed = create<Feed>(() => initial);

export const preferencesChanged = () => useFleetFeed.setState((state) => ({ preferences: state.preferences + 1 }));

const paths = (folders: readonly WorkspaceFolder[]) => [...new Set(folders.map((folder) => folder.cwd))];
type DesktopState = ReturnType<typeof useDesktopStore.getState>;
const connected = (state: DesktopState) => state.connection?.phase === "connected";

let readAll: (() => void) | null = null;
/** 다른 저장소를 모두 다시 읽는다. */
export const refreshFleet = () => readAll?.();

/** 읽기를 시작한다. 돌려준 함수를 부르면 멈춘다. */
export function observeFleet(request: GatewayRequest): () => void {
  const pending = new Set<string>();
  let epoch = 0, running = false, lastAll = 0;
  const put = (path: string, read: FleetAttention | null | undefined) => {
    const reads = new Map(useFleetFeed.getState().reads);
    if (read === undefined) reads.delete(path); else reads.set(path, read);
    useFleetFeed.setState({ reads });
  };
  /** 연결된 저장소의 조회가 실패했다. 옛 목록을 지금의 목록으로 보이지 않는다. */
  const failed = ({ kernel }: DesktopState) => kernel.phase === "failed" || (kernel.phase === "attached" && kernel.attentionFailed === true);
  /** 연결된 저장소이고 커널의 답을 이미 안다: 항목이거나 실패이다. 그 답이 가장 새롭다. */
  const isLive = (path: string) => {
    const state = useDesktopStore.getState();
    return state.kernel.workspace === path && (failed(state) || (state.kernel.phase === "attached" && state.kernel.attentionItems !== null));
  };

  // 한 번에 하나만 읽는다: Gateway 의 연결 하나를 다른 요청과 함께 쓴다.
  async function drain() {
    if (running) return;
    running = true;
    const run = epoch;
    for (const path of pending) {
      pending.delete(path);
      if (isLive(path)) continue;
      let read: FleetAttention | null = null;
      try {
        const answer = await request<FleetAttention>(KERNEL_METHOD.fleet_attention, { workspace: path });
        if (answer && (answer.kernel === null || (typeof answer.kernel === "string" && answer.kernel)) && Array.isArray(answer.items)) read = answer;
      } catch { /* 멈춘 커널이나 옛 Gateway 는 할 일이 없다고 확인해 주지 못한다. */ }
      if (run !== epoch) return;
      if (!isLive(path)) put(path, read);
    }
    running = false;
    useFleetFeed.setState({ reading: false });
  }
  const read = (targets: readonly string[], shown: boolean) => {
    if (targets.length === 0) return;
    for (const path of targets) pending.add(path);
    if (shown) useFleetFeed.setState({ reading: true });
    void drain();
  };
  const everything = (shown: boolean) => {
    const state = useDesktopStore.getState();
    if (!connected(state)) return;
    lastAll = Date.now();
    const { reads } = useFleetFeed.getState();
    // shortcut: 커널이 있었던 적이 없는 폴더(목록의 대부분이다)는 간격마다 묻지 않는다. 다른 창이 그 저장소의 첫 커널을 켜면 현황판을 열거나 다시 읽을 때 안다.
    read(paths(state.folders).filter((path) => shown || reads.get(path)?.kernel !== null), shown);
  };
  const unread = (state: DesktopState) => read(paths(state.folders).filter((path) => !useFleetFeed.getState().reads.has(path) && !pending.has(path)), true);
  const mirror = ({ kernel }: DesktopState) => {
    if (kernel.phase === "attached" && kernel.workspace && kernel.kernel && kernel.attentionItems) put(kernel.workspace, { kernel: kernel.kernel, items: [...kernel.attentionItems] });
  };

  const start = useDesktopStore.getState();
  useFleetFeed.setState({ reads: new Map(), reading: false });
  if (connected(start)) { mirror(start); everything(true); }
  readAll = () => everything(true);
  const unsubscribe = useDesktopStore.subscribe((state, before) => {
    if (!connected(state)) {
      if (!connected(before)) return;
      ++epoch; running = false; pending.clear();
      useFleetFeed.setState({ reads: new Map(), reading: false });
      return;
    }
    if (state.kernel !== before.kernel) {
      mirror(state);
      // 저장소를 옮기는 동안의 null 은 실패가 아니다. 마지막으로 확인한 목록을 남긴다.
      if (failed(state) && !failed(before) && state.kernel.workspace) put(state.kernel.workspace, undefined);
    }
    if (!connected(before)) everything(true);
    else if (state.folders !== before.folders || state.kernel.workspace !== before.kernel.workspace) unread(state);
  });
  const timer = window.setInterval(() => { if (!document.hidden && !running) everything(false); }, FLEET_READ_MS);
  const visible = () => { if (!document.hidden && Date.now() - lastAll >= FLEET_READ_MS) everything(false); };
  document.addEventListener("visibilitychange", visible);
  return () => {
    ++epoch; readAll = null;
    unsubscribe();
    window.clearInterval(timer);
    document.removeEventListener("visibilitychange", visible);
  };
}

export interface FleetRow { demand: FleetDemand; pinned: boolean; snoozed: boolean }

/** 답을 읽은 저장소이다. 연결된 저장소가 앞이다. */
function readRepositories(attached: string | null, folders: readonly WorkspaceFolder[], reads: Feed["reads"]): RepositoryItems[] {
  return [...new Set([...(attached ? [attached] : []), ...paths(folders)])]
    .flatMap((workspace) => { const read = reads.get(workspace); return read?.kernel ? [{ workspace, kernel: read.kernel, items: read.items }] : []; });
}

function useRepositories(): RepositoryItems[] {
  const folders = useDesktopStore((state) => state.folders);
  const attached = useDesktopStore((state) => state.kernel.workspace);
  const reads = useFleetFeed((state) => state.reads);
  return useMemo(() => readRepositories(attached, folders, reads), [attached, folders, reads]);
}

/** 모든 저장소의 확인 항목이다. */
export function useFleetItems(): AttentionItem[] {
  const repositories = useRepositories();
  return useMemo(() => repositories.flatMap((each) => each.items), [repositories]);
}

function toRow(demand: FleetDemand): FleetRow {
  if (demand.kind !== "item") return { demand, pinned: false, snoozed: false };
  const { pinned, snoozedUntil } = readAttentionPreference(localStorage, demand.kernel, demand.item);
  return { demand, pinned, snoozed: snoozedUntil !== null && snoozedUntil > Date.now() };
}

/** 지금의 할 일과, 끝났지만 읽지 않은 대화이다 (최근 것이 앞). 화면 밖에서 (단축키) 쓴다. `complete` 가 아니면 할 일이 없다고 말하지 않는다. */
export function currentFleet(): { rows: FleetRow[]; unread: string[]; complete: boolean } {
  const state = useDesktopStore.getState();
  const { reads, reading } = useFleetFeed.getState();
  const repositories = readRepositories(state.kernel.workspace, state.folders, reads);
  const threads = currentPcThreads();
  return {
    rows: fleetDemands({ ...threads, goals: useGoalFeed.getState().goals ?? [], repositories }).map(toRow),
    unread: allThreads(threads.folders).filter((thread) => threadMark(thread, threads.marks) === "unread").map(({ id }) => id),
    complete: connected(state) && !threads.claudeUnknown && !reading && [state.kernel.workspace, ...paths(state.folders)].every((path) => !path || reads.get(path)),
  };
}

/** 할 일의 줄이다. 배지의 수는 미루지 않은 줄의 수이고, 현황판의 "할 일 N개" 와 같다. */
export function useFleetRows(): { rows: FleetRow[]; repositories: RepositoryItems[] } {
  const threads = usePcThreads();
  const goals = useGoalFeed((state) => state.goals);
  const preferences = useFleetFeed((state) => state.preferences);
  const repositories = useRepositories();
  // 미룬 시간이 지나면 다시 센다. 다른 창이 바꾼 것도 받는다.
  const [clock, redraw] = useState(0);
  useEffect(() => {
    const changed = (event: StorageEvent) => { if (isAttentionPreferenceEvent(event.key)) redraw((value) => value + 1); };
    window.addEventListener("storage", changed);
    const timer = window.setInterval(() => redraw((value) => value + 1), 30_000);
    return () => { window.removeEventListener("storage", changed); window.clearInterval(timer); };
  }, []);
  const demands = useMemo(() => fleetDemands({ ...threads, goals: goals ?? [], repositories }), [threads, goals, repositories]);
  const rows = useMemo(() => demands.map(toRow), [demands, preferences, clock]);
  return { rows, repositories };
}
