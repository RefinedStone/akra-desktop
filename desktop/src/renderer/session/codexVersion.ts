// 생성 타입의 codex 버전과 Gateway 가 실행한 codex 버전을 비교한다 (04 §9). 다르면 연결 진단에서 말한다.
import { t } from "../../shared/i18n";

const VERSION_PATTERN = /\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?/;

function extractCodexVersion(text: string | null | undefined): string | null {
  return text ? (VERSION_PATTERN.exec(text)?.[0] ?? null) : null;
}

/** Akra 의 봇, 읽기 전용 위임, 이슈 판정이 받는 가장 낮은 판이다. 정본은 Rust 의 `codex_thread.rs` (`MIN_CODEX`) 이다. */
const MIN_ISOLATED_CODEX = "0.145.0";

/** 그 셋에 너무 오래된 Codex 이면 그 판이다. 판을 모르거나 소스에서 만든 0.0.0 이면 null 이다. */
export function tooOldCodex(text: string | null | undefined): string | null {
  const version = extractCodexVersion(text);
  if (!version) return null;
  const [numbers = "", ahead] = version.split("-", 2);
  const order = numbers.localeCompare(MIN_ISOLATED_CODEX, "en", { numeric: true });
  return numbers !== "0.0.0" && (order < 0 || (order === 0 && ahead !== undefined)) ? version : null;
}

/** 지금 판과 할 일이다. */
export const codexTooOldNote = (version: string): string => t("session.codexTooOld", { min: MIN_ISOLATED_CODEX, version });

/** 전역 AGENTS.md 가 있을 때 봇이 받는 가장 낮은 판이다. 정본은 Rust 의 `ISOLATING_CODEX` 이다. */
const MIN_WITH_GLOBAL_INSTRUCTIONS = "0.179.0";

/** 봇이 쉬는 까닭이다. 가장 낮은 판을 넘었는데도 쉬면 전역 AGENTS.md 때문이다. */
export const botCodexNote = (version: string): string => tooOldCodex(version) ? codexTooOldNote(version)
  : t("session.codexGlobalInstructions", { min: MIN_WITH_GLOBAL_INSTRUCTIONS, version });

export interface CodexVersionCheck {
  generated: string | null;
  gateway: string | null;
  matches: boolean;
}

export function checkCodexVersion(generatedText: string, gatewayText: string | null): CodexVersionCheck {
  const generated = extractCodexVersion(generatedText);
  const gateway = extractCodexVersion(gatewayText);
  return { generated, gateway, matches: generated !== null && generated === gateway };
}

/** 버전이 다를 때 사람에게 하는 말이다. 같거나 아직 모르면 null 이다. */
export function codexVersionNote(check: CodexVersionCheck | null): string | null {
  if (!check?.generated || !check.gateway || check.matches) return null;
  return t("session.codexVersionNote", { built: check.generated, used: check.gateway });
}
