/** 앱 안의 터미널에서 연 대화에 글을 넣는 함수이다. 넣었으면 true 이다. 키는 대화의 id 이다. */
export const conversationTerminals = new Map<string, (text: string) => boolean>();

const seen = new Set<string>();

/** 터미널에서 닫힌 대화를 지운다. 그 뒤에 같은 대화를 여는 터미널은 앱의 것이 아닐 수 있다. `now` 가 없으면 읽지 못한 것이므로 다음에 읽은 것과 비교한다. */
export function forgetEnded(now: Readonly<Record<string, unknown>> | null): void {
  if (!now) return;
  for (const id of seen) {
    if (now[id]) continue;
    seen.delete(id);
    conversationTerminals.delete(id);
  }
  for (const id of Object.keys(now)) seen.add(id);
}
