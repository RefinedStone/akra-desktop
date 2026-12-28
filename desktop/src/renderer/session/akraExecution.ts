import { t } from "../../shared/i18n";

/** ChatGPT PoC thread 의 도구 실행 위치이다 (plan 38 §5.2, §5.6). shim 이 thread 에 붙인 `akraExecution` 을 읽는다. */
export interface ToolHostChoice { id: string; label: string; location: "local" | "remote" }
export interface AkraExecution {
  /** false 이면 S4 이전에 만든 thread 이다. 새 턴은 거절된다. */
  recorded: boolean;
  /** null 이면 도구 없는 thread 이다. */
  toolHost: ToolHostChoice | null;
  /** 이 PC 의 workspace 이다. 원격 thread 는 null 이다. */
  workspace: string | null;
}
export interface ToolHostList { hosts: ToolHostChoice[]; defaultToolHost: string | null }

const record = (value: unknown): Record<string, unknown> | null =>
  value && typeof value === "object" && !Array.isArray(value) ? value as Record<string, unknown> : null;

function toolHostChoice(value: unknown): ToolHostChoice | null {
  const host = record(value);
  if (!host || typeof host.id !== "string" || typeof host.label !== "string"
    || (host.location !== "local" && host.location !== "remote")) return null;
  return { id: host.id, label: host.label, location: host.location };
}

/** 모양이 틀리면 undefined 이다. 화면은 그때 실행 위치를 보이지 않는다. */
export function akraExecution(thread: unknown): AkraExecution | undefined {
  const value = record(record(thread)?.akraExecution);
  if (!value || typeof value.recorded !== "boolean") return undefined;
  const toolHost = value.toolHost === null ? null : toolHostChoice(value.toolHost);
  if (toolHost === null && value.toolHost !== null) return undefined;
  const workspace = typeof value.workspace === "string" ? value.workspace : null;
  return { recorded: value.recorded, toolHost, workspace };
}

/** `toolHost/list` 의 응답이다. 틀린 항목은 버린다. */
export function toolHostList(value: unknown): ToolHostList {
  const list = record(value);
  const hosts = Array.isArray(list?.data) ? list.data.map(toolHostChoice).filter((host): host is ToolHostChoice => host !== null) : [];
  const defaultToolHost = typeof list?.defaultToolHost === "string" && hosts.some(host => host.id === list.defaultToolHost) ? list.defaultToolHost : null;
  return { hosts, defaultToolHost };
}

export function isRemoteExecution(execution: AkraExecution | undefined | null): boolean {
  return execution?.toolHost?.location === "remote";
}

export function toolHostText(host: ToolHostChoice): string {
  return `${host.label} (${host.location === "remote" ? t("common.remote") : t("common.thisPc")})`;
}

export function executionText(execution: AkraExecution): string {
  if (!execution.recorded) return t("session.placeUnrecorded");
  return execution.toolHost ? t("session.place", { place: toolHostText(execution.toolHost) }) : t("common.noTools");
}

/**
 * 사이드바 묶음이다 (plan 38 §5.6). 원격이 아닌 대화(이 PC, 도구 없음, 기록 없음)는 묶지 않고 맨 앞에 둔다. 원격 대화는
 * tool host id 마다 묶는다. label 은 중복될 수 있으므로 같은 label 이 둘 이상이면 id 를 붙인다. 각 묶음 안의 순서는 그대로이다.
 */
export function executionGroups<T extends { execution?: AkraExecution }>(threads: readonly T[]): { ungrouped: T[]; remote: Array<{ id: string; title: string; threads: T[] }> } {
  const ungrouped: T[] = [];
  const remote = new Map<string, { id: string; label: string; threads: T[] }>();
  for (const thread of threads) {
    const host = thread.execution?.toolHost;
    if (host?.location !== "remote") { ungrouped.push(thread); continue; }
    const group = remote.get(host.id) ?? { id: host.id, label: host.label, threads: [] };
    group.threads.push(thread);
    remote.set(host.id, group);
  }
  const labels = new Map<string, number>();
  for (const group of remote.values()) labels.set(group.label, (labels.get(group.label) ?? 0) + 1);
  return {
    ungrouped,
    remote: [...remote.values()].map((group) => ({
      id: group.id,
      title: t("session.remoteGroup", { name: (labels.get(group.label) ?? 0) > 1 ? `${group.label} (${group.id})` : group.label }),
      threads: group.threads,
    })),
  };
}
