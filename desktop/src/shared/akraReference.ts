// `akra:` 참조이다 (plan 36 §5.8). 답변의 링크와 `ui_open` 이 같은 모양을 쓴다. 모양만 검사한다: 그 위치가 지금
// 열 수 있는지는 여는 쪽이 정한다. 틀린 참조는 null 이다.

export type AkraReference =
  | { kind: "panel"; id: string }
  | { kind: "review"; path: string; line?: number }
  | { kind: "commit"; sha: string }
  | { kind: "task"; id: string }
  | { kind: "thread"; id: string };

const MAX_LENGTH = 2048;
const PANEL_ID = /^[a-z][a-z0-9.-]{0,63}$/;
const SHA = /^[0-9a-f]{7,64}$/;
const ID = /^[A-Za-z0-9._:-]{1,128}$/;

/** 저장소 안의 상대 경로만 받는다: 절대 경로, 역슬래시, `.` 과 `..` 마디, 빈 마디는 틀린 참조이다. */
function isRepositoryPath(path: string): boolean {
  if (path.length === 0 || path.length > 1024 || path.startsWith("/") || /[\\\u0000-\u001f]/.test(path)) return false;
  return path.split("/").every(part => part !== "" && part !== "." && part !== "..");
}

function parseReview(query: string): AkraReference | null {
  const params = new URLSearchParams(query);
  if ([...params.keys()].some(key => key !== "path" && key !== "line") || params.getAll("path").length !== 1 || params.getAll("line").length > 1) return null;
  const path = params.get("path")!;
  if (!isRepositoryPath(path)) return null;
  const line = params.get("line");
  if (line === null) return { kind: "review", path };
  if (!/^[1-9][0-9]{0,8}$/.test(line)) return null;
  return { kind: "review", path, line: Number(line) };
}

export function parseAkraReference(href: string): AkraReference | null {
  if (typeof href !== "string" || href.length > MAX_LENGTH || !href.startsWith("akra:")) return null;
  const body = href.slice("akra:".length);
  if (body.startsWith("review?")) return parseReview(body.slice("review?".length));
  const slash = body.indexOf("/");
  if (slash < 0) return null;
  const kind = body.slice(0, slash), value = body.slice(slash + 1);
  if (kind === "panel") return PANEL_ID.test(value) ? { kind, id: value } : null;
  if (kind === "commit") return SHA.test(value) ? { kind, sha: value } : null;
  if (kind === "task" || kind === "thread") return ID.test(value) ? { kind, id: value } : null;
  return null;
}

export function formatAkraReference(reference: AkraReference): string {
  switch (reference.kind) {
    case "panel": return `akra:panel/${reference.id}`;
    case "commit": return `akra:commit/${reference.sha}`;
    case "task": return `akra:task/${reference.id}`;
    case "thread": return `akra:thread/${reference.id}`;
    case "review": {
      const params = new URLSearchParams({ path: reference.path });
      if (reference.line !== undefined) params.set("line", String(reference.line));
      return `akra:review?${params.toString()}`;
    }
  }
}
