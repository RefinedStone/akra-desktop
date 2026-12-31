// 설정 창이 프로젝트 맥락을 켜고, 잠그고, 잊는 길이다 (plan 65 V2, #4589). 설정 창이 열려 있는 동안만 읽는다.
// `renderer/akra/contextSource.ts` 는 켜진 뒤의 목록만 준다. 켜기 전의 상태와 목록, 켜기와 잠그기의 요청이 없어서 따로 둔다.
import { create } from "zustand";

import { t, type Key } from "../../shared/i18n";
import {
  PROJECT_CHANGED, PROJECT_DISABLED, PROJECT_LIST_UNAVAILABLE, PROJECT_METHODS as methods, READ_STATES, type ClearIndexParams, type ConfigureParams, type ContextStatus,
  type ForgetProjectParams, type ListContextResult, type ListedProject, type LockProjectParams, type Project, type SetClaudeParams, type SetReadingParams,
} from "../../shared/projectContext";
import { JsonRpcError, type JsonRpcClient } from "../rpc/jsonRpcClient";

type Client = Pick<JsonRpcClient, "requestBounded" | "onNotification">;

const WAIT_MS = 25_000;
/** 읽는 동안에만 수를 다시 묻는 간격이다. Gateway 가 바뀐 것을 알리면 그것이 먼저이다. */
const PROGRESS_MS = 5_000;
/** 거두지 못한 동의를 다시 거두는 간격이다. */
const STOP_AGAIN_MS = 10_000;
/** 이어서 온 알림은 한 번만 읽는다. */
const CHANGED_MS = 1_000;

export interface ContextLink { readonly client: Client }
/** 이 창의 로컬 Gateway 이다. 접속마다 새 객체이고, 접속하지 않았거나 원격이면 null 이다. */
export const useContextLink = create<{ link: ContextLink | null }>(() => ({ link: null }));

export function linkContextSettings(client: Client): () => void {
  const link = { client };
  useContextLink.setState({ link });
  return () => { if (useContextLink.getState().link === link) useContextLink.setState({ link: null }); };
}

/** 동의한 적이 있으면 거둔다. 맥락을 켜거나 끄지 않는다. 되지 않으면 `ended` 가 참이 될 때까지 다시 한다. */
export async function stopClaudeTalks({ client }: ContextLink, ended: () => boolean): Promise<void> {
  while (!ended()) {
    try {
      const status = await client.requestBounded<ContextStatus>(methods.status, {}, WAIT_MS);
      // 답을 기다리는 동안 다시 켰을 수 있다. 그 뒤의 새 동의를 거두지 않는다.
      if (ended() || status?.claudeTalks !== true) return;
      await client.requestBounded(methods.setClaude, { read: false } satisfies SetClaudeParams, WAIT_MS);
      return;
    } catch (error) {
      // 맥락을 모르는 Gateway 이다.
      if (error instanceof JsonRpcError && error.code === -32601) return;
    }
    await new Promise((done) => setTimeout(done, STOP_AGAIN_MS));
  }
}

export type Phase = "off" | "reading" | "retrying" | "cleared" | "paused" | "failed" | "done";

/** 화면의 단계이다. 표는 plan 65 D1 의 M1 계약에 있고, 본보기는 `progressByPhase` 이다. */
export function phaseOf({ enabled, progress: { state, readTalks, failedTalks, totalTalks } }: ContextStatus): Phase {
  if (!enabled) return "off";
  const tried = readTalks + failedTalks;
  if (state === "reading") return failedTalks > 0 && tried === totalTalks ? "retrying" : "reading";
  if (state === "stopped" && tried === 0) return "cleared";
  if (state === "stopped" && tried < totalTalks) return "paused";
  return failedTalks > 0 ? "failed" : "done";
}

type Doing = "turnOn" | "turnOff" | "lock" | "forget" | "clear" | "reading" | "claude";

export interface ContextView {
  readonly status: ContextStatus;
  /** 아직 읽지 않았으면 null 이다. */
  readonly projects: readonly ListedProject[] | null;
  /** 잊은 프로젝트의 폴더이다. 목록과 함께 읽는다. */
  readonly forgotten: readonly string[];
  /** 켜면서 잠그려고 고른 프로젝트이다. 고르는 중이 아니면 null 이다. 이미 잠긴 것은 들지 않는다. */
  readonly picks: ReadonlySet<string> | null;
  /** 답을 기다리는 일이다. 그동안 다른 일을 보내지 않는다. */
  readonly doing: Doing | null;
  /** 마지막 읽기가 되지 않았다. 보이는 것은 앞에서 읽은 것이다. */
  readonly unread: boolean;
  readonly note: { readonly failed: boolean; readonly text: string } | null;
}

/** 모양이 다른 답을 켜졌다고 읽지 않는다. */
function statusOf(value: ContextStatus): ContextStatus {
  const progress = value?.progress;
  if (typeof value?.enabled !== "boolean" || !["boolean", "undefined"].includes(typeof value.claudeTalks) || !READ_STATES.includes(progress?.state)
      || ![progress.readTalks, progress.failedTalks, progress.totalTalks].every(Number.isSafeInteger)) throw new Error("invalid project context status");
  return value;
}

const failure = (key: Extract<Key, `projectContext.failed.${string}`>) => ({ failed: true, text: t(key) });

/** 되지 않은 까닭이다. `now` 는 그 뒤에 다시 읽은 상태이다. Gateway 의 글은 화면에 보이지 않는다. */
function failureOf(error: unknown, doing: Doing, now: ContextView): ContextView["note"] {
  // 답을 잃었거나 다른 창이 먼저 했다. 다시 읽어서 된 것을 보았으면 실패가 아니다. 잠그지 못한 것은 `read` 가 적었다.
  if (!now.unread && doing === (now.status.enabled ? "turnOn" : "turnOff")) return now.note;
  const reason = error instanceof JsonRpcError ? error.message : null;
  if (reason === "project_context_stale") return failure(doing === "turnOn" ? "projectContext.failed.listChanged" : "projectContext.failed.projectChanged");
  if (reason === PROJECT_DISABLED) return failure("projectContext.failed.off");
  if (reason === PROJECT_LIST_UNAVAILABLE) return failure("projectContext.failed.noList");
  return failure(doing === "turnOn" && !now.unread ? "projectContext.failed.turnOn" : "projectContext.failed.unknown");
}

export type ContextSettings = ReturnType<typeof openContextSettings>;

export function openContextSettings(link: ContextLink) {
  const { client } = link;
  let view: ContextView | null = null;
  let stopped = false;
  /** 창을 닫았거나 접속이 바뀌었다. 그 뒤에는 보내지 않고, 늦게 온 답도 쓰지 않는다. */
  const closed = () => stopped || useContextLink.getState().link !== link;
  /** 쓰기가 시작하거나 끝나면 오른다. 그 전에 시작한 읽기의 답은 앞의 상태이므로 버린다. */
  let writes = 0;
  let reading: Promise<void> | undefined, dirty = false, full = false;
  let progressTimer: ReturnType<typeof setTimeout> | undefined, changedTimer: ReturnType<typeof setTimeout> | undefined;
  const listeners = new Set<() => void>();
  const request = <T>(method: string, params: object) => client.requestBounded<T>(method, params, WAIT_MS);

  function set(next: ContextView): void {
    if (closed()) return;
    view = next;
    if (phaseOf(next.status) === "reading" || phaseOf(next.status) === "retrying") {
      progressTimer ??= setTimeout(() => { progressTimer = undefined; void refresh(false); }, PROGRESS_MS);
    }
    listeners.forEach((listener) => listener());
  }

  async function read(list: boolean): Promise<void> {
    const started = writes;
    const late = () => closed() || started !== writes;
    try {
      let status = statusOf(await request(methods.status, {}));
      if (late()) { dirty = true; return; }
      if (!view) set({ status, projects: null, forgotten: [], picks: null, doing: null, unread: false, note: null });
      let projects: ContextView["projects"] = null, forgotten = view!.forgotten;
      if (status.enabled || view?.picks) {
        projects = view?.projects ?? null;
        if (list || !projects || view?.picks) ({ projects, forgottenFolders: forgotten = [] } = await request<ListContextResult>(methods.list, {}));
        if (late()) { dirty = true; return; }
        // 켜져 있으면 목록을 만들 때 전체 수와 읽기 상태도 바뀐다.
        if (list && status.enabled) status = statusOf(await request(methods.status, {}));
      }
      if (late()) { dirty = true; return; }
      let { picks, note } = view!;
      if (picks && projects) {
        const open = new Set(projects.flatMap(({ project }) => project.locked ? [] : [project.id]));
        picks = new Set([...picks].filter((id) => open.has(id)));
        // 다른 창에서 먼저 켰다. 고른 것이 잠긴 것처럼 보이지 않게 한다.
        if (status.enabled && picks.size > 0) note = failure("projectContext.failed.notLocked");
      }
      set({ ...view!, status, projects, forgotten, picks: status.enabled ? null : picks, unread: false, note });
    } catch (error) {
      if (late()) { dirty = true; return; }
      if (view) set({ ...view, unread: true });
      // 맥락을 모르는 Gateway 이다. 이 접속에서는 다시 묻지 않는다.
      else if (error instanceof JsonRpcError && error.code === -32601) stopped = true;
    }
  }

  /** `list` 가 거짓이면 읽은 수만 다시 읽는다. 부른 뒤에 시작한 읽기가 끝나면 끝난다. */
  function refresh(list = true): Promise<void> {
    if (closed()) return Promise.resolve();
    dirty = true;
    full ||= list;
    return reading ??= (async () => {
      while (dirty && !closed()) {
        const all = full;
        dirty = full = false;
        await read(all);
        // 버린 읽기를 다시 할 때 목록도 다시 읽는다.
        if (dirty) full ||= all;
      }
    })().finally(() => {
      reading = undefined;
      if (dirty) return refresh(full);
    });
  }

  /** 한 번에 하나만 보낸다. 답이 온 뒤에만 화면을 바꾸고, 되지 않으면 지금의 상태를 읽어 보인 뒤에 말한다. */
  async function write(doing: Doing, send: () => Promise<Partial<ContextView>>): Promise<void> {
    if (closed() || !view || view.doing) return;
    writes += 1;
    set({ ...view, doing, note: null });
    try {
      const change = await send();
      writes += 1;
      set({ ...view, ...change, doing: null });
      void refresh();
    } catch (error) {
      writes += 1;
      await refresh();
      set({ ...view, doing: null, note: failureOf(error, doing, view) });
    }
  }

  const askClaude = async (read: boolean) => {
    const status = statusOf(await request(methods.setClaude, { read } satisfies SetClaudeParams));
    if (status.claudeTalks !== read) throw new Error("the Claude Code answer did not change");
    return status;
  };

  const unsubscribe = client.onNotification((method) => {
    if (method === PROJECT_CHANGED) changedTimer ??= setTimeout(() => { changedTimer = undefined; void refresh(); }, CHANGED_MS);
  });
  void refresh();

  return {
    getSnapshot: () => view,
    subscribe(listener: () => void) { listeners.add(listener); return () => { listeners.delete(listener); }; },
    refresh: () => refresh(),
    /** 잠글 프로젝트를 고르기 시작한다. 아직 아무것도 켜지 않는다. */
    begin() {
      if (!view || view.doing || view.status.enabled) return;
      // 켜지 않고 창이 사라진 때의 답이다. 다시 묻기 전에는 그 기록의 목록도 읽지 않는다.
      if (view.status.claudeTalks) return void write("claude", async () => ({ status: await askClaude(false), picks: new Set() }));
      set({ ...view, picks: new Set(), note: null });
      void refresh();
    },
    /** 켜지 않기로 했으므로 고르면서 한 동의도 거둔다. */
    cancel() {
      if (!view || view.doing) return;
      const chosen = { picks: null, projects: null, note: null };
      if (view.status.claudeTalks) void write("claude", async () => ({ status: await askClaude(false), ...chosen }));
      else set({ ...view, ...chosen });
    },
    pick(ids: readonly string[], locked: boolean) {
      if (!view?.picks || view.doing) return;
      const picks = new Set(view.picks);
      for (const id of ids) if (locked) picks.add(id); else picks.delete(id);
      set({ ...view, picks });
    },
    turnOn: async () => view?.projects ? write("turnOn", async () => {
      const lockedProjects = [...view?.picks ?? []];
      const status = statusOf(await request(methods.configure, { enabled: true, lockedProjects } satisfies ConfigureParams));
      if (!status.enabled) throw new Error("project context is still off");
      return { status, picks: null,
        projects: view?.projects?.map((each) => lockedProjects.includes(each.project.id) ? { ...each, project: { ...each.project, locked: true } } : each) ?? null };
    }) : undefined,
    turnOff: () => write("turnOff", async () => {
      const status = statusOf(await request(methods.configure, { enabled: false, lockedProjects: [] } satisfies ConfigureParams));
      if (status.enabled) throw new Error("project context is still on");
      return { status, projects: null };
    }),
    lock: ({ id, generation }: Project, locked: boolean) => write("lock", async () => {
      const project = await request<Project>(methods.lock, { projectId: id, locked, expectedGeneration: generation } satisfies LockProjectParams);
      return { projects: view?.projects?.map((each) => each.project.id === id ? { ...each, project } : each) ?? null };
    }),
    forget: ({ id, name, generation }: Project) => write("forget", async () => {
      await request(methods.forget, { projectId: id, expectedGeneration: generation } satisfies ForgetProjectParams);
      return { projects: view?.projects?.filter(({ project }) => project.id !== id) ?? null,
        note: { failed: false, text: t("projectContext.forgot", { name }) } };
    }),
    clear: () => write("clear", async () => ({
      status: statusOf(await request(methods.clearIndex, { projectId: null } satisfies ClearIndexParams)),
      note: { failed: false, text: t("projectContext.cleared") },
    })),
    setReading: (on: boolean) => write("reading", async () => ({
      status: statusOf(await request(methods.setReading, { reading: on } satisfies SetReadingParams)),
    })),
    /** 켜기 전에는 목록이 바뀌고, 켠 뒤에는 읽기도 시작하거나 멈춘다. */
    readClaude: (read: boolean) => write("claude", async () => {
      // 켜기 전의 목록은 이 답으로 달라진다. 답을 잃어도, 새 목록을 보기 전에는 켤 수 없다: 잠글 것을 보지 못한 채로 켜게 된다.
      if (!view!.status.enabled) set({ ...view!, projects: null });
      const status = await askClaude(read);
      // 답을 기다리는 동안 설정을 닫았다.
      if (stopped && read && !status.enabled) await askClaude(false);
      return { status, note: status.enabled && !read ? { failed: false, text: t("projectContext.claudeStopped") } : null };
    }),
    /** 켜지 않고 닫으면 고르면서 한 동의도 거둔다. 거두지 못하면 `begin` 이 거둔다. */
    dispose() {
      if (!closed() && view?.picks && view.status.claudeTalks && view.doing !== "turnOn") askClaude(false).catch(() => {});
      stopped = true;
      clearTimeout(progressTimer);
      clearTimeout(changedTimer);
      unsubscribe();
      listeners.clear();
    },
  };
}
