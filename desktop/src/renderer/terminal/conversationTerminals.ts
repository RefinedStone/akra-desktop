/** 앱 안의 터미널에서 연 대화에 글을 넣는 함수이다. 넣었으면 true 이다. 키는 대화의 id 이다. */
export const conversationTerminals = new Map<string, (text: string) => boolean>();

/** 대화가 터미널에서 닫혔다. 그 뒤에 같은 대화를 여는 터미널은 앱의 것이 아닐 수 있다. `now` 가 없으면 아직 열려 있는지 모른다. */
export function forgetEnded(now: Readonly<Record<string, unknown>> | null, before: Readonly<Record<string, unknown>> | null): void {
  for (const id of Object.keys(before ?? {})) if (!now?.[id]) conversationTerminals.delete(id);
}
