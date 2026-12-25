import type { CommandAction } from "../../shared/protocol/generated/v2/CommandAction";

/**
 * 셸을 뺀 명령이다. Codex 의 `command` 는 셸의 경로부터 시작하고 (Windows 에서 150자쯤), 명령은 따옴표로 감싼 글이다.
 * `unknown` 동작 하나만 명령 전체를 그대로 준다. 다른 동작의 글은 일부일 수 있어서 쓰지 않는다.
 */
export function commandScript(command: string, actions: readonly CommandAction[] | null | undefined): string {
  const only = actions?.length === 1 ? actions[0] : undefined;
  return only?.type === "unknown" && only.command ? only.command : command;
}

const SETUP = /^(?:\s*(?:\$(?:ErrorActionPreference|ProgressPreference|OutputEncoding|PSNativeCommandUseErrorActionPreference)\s*=|\[Console\]::\w+\s*=|\$env:\w+\s*=|Set-StrictMode\b|(?:Set|Push)-Location\b|cd\b)(?:'[^']*'|"[^"]*"|[^;\n&'"])*(?:;|\n|&&))+/i;

/** 앞에 있는 글자 설정, 환경 변수, 폴더 이동을 건너뛴다. 이것만으로는 무엇을 했는지 알 수 없다. 이것만 있으면 그대로 둔다. */
export function withoutSetup(script: string): string {
  return script.replace(SETUP, "").trim() || script;
}
