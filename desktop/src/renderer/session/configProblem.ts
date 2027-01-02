// Codex 가 읽지 못한 설정 파일(config.toml)이다. 읽지 못하면 대화를 열거나 시작하는 요청이 모두 실패한다.
import { create } from "zustand";

export interface ConfigProblem {
  readonly path: string;
  readonly line: number;
  /** Codex 가 준 까닭이다. 고치지 않고 보인다. */
  readonly detail: string;
}

export const useConfigProblem = create<{ problem: ConfigProblem | null }>(() => ({ problem: null }));

/** 설정 파일의 오류이면 어디인지 읽는다. `failed to reload config: <경로>:<줄>:<칸>: <까닭>` 이다 (Codex 0.167 에서 확인). */
export function configProblem(message: string): ConfigProblem | undefined {
  const [, path, line, detail] = /^failed to reload config: (.+?\.toml):(\d+):\d+: ([\s\S]+)$/.exec(message) ?? [];
  return path && detail ? { path, line: Number(line), detail: detail.trim() } : undefined;
}
