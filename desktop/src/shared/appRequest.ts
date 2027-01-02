import { t } from "./i18n";

// Codex 앱이 보낸 사용자 메시지이다. 앱은 붙인 파일이나 브라우저의 상태를 글 앞에 넣고, 사람의 말을 `## My request:` 뒤에 둔다
// (`for Codex` 가 붙은 제목은 전의 모양이다). 예약 작업은 사람 대신 `<heartbeat>` 를 보낸다.
// 아는 모양이 처음부터 제목까지 이어질 때만 자른다. 브라우저 상태 안의 제목은 사람의 말이 아니다.
const REQUEST = /^\s*(?=<in-app-browser-context[ >]|# Files )(?:<in-app-browser-context[ >][^]*?<\/in-app-browser-context>\s*)?(?:# Files (?:mentioned|pasted) by the user:[^]*?\n)?## My request(?: for Codex)?:[ \t]*\r?\n/;
const HEARTBEAT = /^\s*<heartbeat>[^]*?<instructions>([^]*)<\/instructions>\s*<\/heartbeat>\s*$/;
const FILE = /^## (.*?): ((?:[A-Za-z]:[\\/]|[\\/~]).*)$/gm;
// Claude Code 는 붙여넣은 글을 태그로 감싼다. 두 태그의 id 가 같다. 목록의 미리보기는 잘려서 닫는 태그가 없을 수 있다.
const PASTED = /<pasted_content id="([^"\n]+)">\r?\n?([^]*?)\r?\n?<\/pasted_content id="\1">/g;
const PASTED_CUT = /^\s*<pasted_content id="[^"\n]+">\s*/;
export const HEARTBEAT_LABEL = t("shared.scheduledMessage");

/** 붙여넣은 글이 있는 메시지를 초안에 다시 넣을 글이다. 붙여넣은 글은 태그만 빼고 그대로 둔다. 붙여넣은 글이 없으면 null 이다. */
export function pastedDraft(text: string): string | null {
  const words = text.replace(REQUEST, "");
  const draft = words.replace(PASTED, (_, _id, pasted: string) => pasted);
  return draft === words ? null : draft.trim();
}

/** 사람의 말과 함께 붙여넣은 글이다. 붙여넣은 글뿐이면 그것이 사람의 말이므로 없다. */
export function pastedTexts(text: string): string[] {
  const words = text.replace(REQUEST, "");
  return words.replace(PASTED, "").trim() ? [...words.matchAll(PASTED)].map(([, , pasted]) => pasted!) : [];
}

/** 사람이 쓴 말만 준다. 이 모양이 아닌 글은 그대로 준다. */
export function requestText(text: string): string {
  const scheduled = HEARTBEAT.exec(text)?.[1];
  if (scheduled !== undefined) return `${HEARTBEAT_LABEL}\n${scheduled.trim()}`;
  const words = text.replace(REQUEST, "");
  if (!words.includes("<pasted_content id=")) return words;
  return words.replace(PASTED, "").replace(PASTED_CUT, "").trim() || (pastedDraft(text) ?? words);
}

/** 앱이 글 앞에 적은 파일이다. */
export function requestFiles(text: string): { name: string; path: string }[] {
  const context = REQUEST.exec(text)?.[0] ?? "";
  return [...context.matchAll(FILE)].map(([, name, path]) => ({ name: name!, path: path!.trim() }));
}
