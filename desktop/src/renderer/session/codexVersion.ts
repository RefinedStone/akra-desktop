// 생성 타입의 codex 버전과 Gateway 가 실행한 codex 버전을 비교한다 (04 §9). 다르면 연결 진단에서 말한다.

const VERSION_PATTERN = /\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?/;

function extractCodexVersion(text: string | null | undefined): string | null {
  return text ? (VERSION_PATTERN.exec(text)?.[0] ?? null) : null;
}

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
  return `이 Akra 의 화면은 Codex ${check.generated} 에 맞춰 만들었습니다. 지금 쓰는 Codex 는 ${check.gateway} 입니다. 보이지 않거나 다르게 보이는 것이 있으면 이 차이 때문일 수 있습니다.`;
}
