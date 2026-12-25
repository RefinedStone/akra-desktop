// Codex 앱이 보낸 사용자 메시지이다. 앱은 붙인 파일이나 브라우저의 상태를 글 앞에 넣고, 사람의 말을 `## My request:` 뒤에 둔다
// (`for Codex` 가 붙은 제목은 전의 모양이다). 예약 작업은 사람 대신 `<heartbeat>` 를 보낸다.
// 아는 모양이 처음부터 제목까지 이어질 때만 자른다. 브라우저 상태 안의 제목은 사람의 말이 아니다.
const REQUEST = /^\s*(?=<in-app-browser-context[ >]|# Files )(?:<in-app-browser-context[ >][^]*?<\/in-app-browser-context>\s*)?(?:# Files (?:mentioned|pasted) by the user:[^]*?\n)?## My request(?: for Codex)?:[ \t]*\r?\n/;
const HEARTBEAT = /^\s*<heartbeat>[^]*?<instructions>([^]*)<\/instructions>\s*<\/heartbeat>\s*$/;
const FILE = /^## (.*?): ((?:[A-Za-z]:[\\/]|[\\/~]).*)$/gm;

/** 사람이 쓴 말만 준다. 이 모양이 아닌 글은 그대로 준다. */
export function requestText(text: string): string {
  const scheduled = HEARTBEAT.exec(text)?.[1];
  return scheduled === undefined ? text.replace(REQUEST, "") : `예약 작업이 보낸 글\n${scheduled.trim()}`;
}

/** 앱이 글 앞에 적은 파일이다. */
export function requestFiles(text: string): { name: string; path: string }[] {
  const context = REQUEST.exec(text)?.[0] ?? "";
  return [...context.matchAll(FILE)].map(([, name, path]) => ({ name: name!, path: path!.trim() }));
}
