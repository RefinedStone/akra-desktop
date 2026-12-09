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
  return `${host.label} (${host.location === "remote" ? "원격" : "이 PC"})`;
}

export function executionText(execution: AkraExecution): string {
  if (!execution.recorded) return "실행 위치 기록 없음 · 새 대화를 만드세요";
  return execution.toolHost ? `실행 위치: ${toolHostText(execution.toolHost)}` : "도구 없음";
}
