// 답의 파일 링크이다. Codex 는 고친 파일을 `[App.tsx](/경로/App.tsx:12)` 처럼 적는다. 이 파일은 화면 저장소를 읽지 않는다.
import { createContext } from "react";

export interface AnswerFile {
  /** 절대 경로이거나 대화의 작업 폴더에서 시작하는 경로이다. */
  path: string;
  line: number | null;
  /** 문서 안의 제목이다: `guide.md#설치` 의 `설치`. */
  heading?: string;
}

/** 답이 가리키는 이 PC 의 파일로 하는 일이다. `folder` 는 대화의 작업 폴더이다. */
export interface AnswerFiles {
  open(folder: string, file: AnswerFile): void;
  /** 문서도 편집기에서 연다. */
  edit(folder: string, path: string): void;
  readImage(folder: string, path: string): Promise<string>;
  /** 영상과 소리의 주소이다. */
  mediaUrl(folder: string, path: string): Promise<string>;
  readDocument(folder: string, path: string): Promise<string>;
  /** 이름마다 그 파일의 경로, 커밋 해시의 전체 ID, 또는 `#123` 의 GitHub 주소이다. 없거나 여럿이면 null 이다. */
  find(folder: string, names: string[]): Promise<(string | null)[]>;
}

/** 사람이 읽을 문서이다. 줄을 가리키는 링크는 고칠 곳이므로 편집기에서 연다. */
export const isDocument = ({ path, line }: AnswerFile): boolean => line === null && /\.(?:md|markdown)$/i.test(path);

/** 문서 맨 앞의 속성(front matter)은 마크다운이 아니므로 코드로 보인다. 그대로 그리면 마지막 속성이 큰 제목이 된다. */
export const documentText = (text: string): string => text.replace(/^\uFEFF?---\r?\n([\s\S]*?)\r?\n---[ \t]*(?=\r?\n|$)/, "```yaml\n$1\n```");

/** 끝의 구분자를 남긴다: `C:` 와 빈 글은 폴더가 아니다. */
export const folderOf = (path: string): string => path.replace(/[^\\/]*$/, "");

/** 파일을 여는 쪽(`path.resolve`)과 같이 `.`, `..`, 겹친 구분자를 없앤 절대 경로이다. 같은 파일은 어디에서 가리켜도 같은 글이다. */
export function fullPath(folder: string, path: string): string {
  const full = (/^(?:[A-Za-z]:)?[\\/]/.test(path) ? path : `${folder.replace(/[\\/]$/, "")}/${path}`).replaceAll("\\", "/");
  const [root = "", ...parts] = full.split("/");
  const kept: string[] = [];
  for (const part of parts) {
    if (part === "..") kept.pop();
    else if (part !== "" && part !== ".") kept.push(part);
  }
  // 앞의 구분자 둘은 네트워크나 WSL 의 폴더이다.
  return `${full.startsWith("//") ? "/" : ""}${[root, ...kept].join("/")}`;
}

/** 파일이 이 PC 에 없는 곳(원격 대화, dot, 이슈 본문)에서는 null 이다. */
export const AnswerFilesContext = createContext<{ folder: string; files: AnswerFiles; /** 글이 문서이면 그 파일의 이름이다. `#제목` 링크가 문서 안에서 간다. */ document?: string; revision?: unknown; /** 턴이 시작하거나 끝나면 바뀐다. */ moment?: unknown; /** 대화의 글이다. 커밋 그래프는 대화의 저장소를 보이므로 문서 안의 커밋은 열지 않는다. */ commits?: true } | null>(null);

/**
 * GitHub 와 같은 규칙으로 제목의 자리를 찾는다: `## 1. 문제 (요약)` 은 `1-문제-요약` 이고, 이미 쓴 이름이면 쓰지 않은 번호가 나올
 * 때까지 `-1`, `-2` 를 붙인다. 없으면 -1 이다.
 */
export function headingIndex(titles: readonly string[], heading: string): number {
  /** 쓴 이름마다 마지막에 붙인 번호이다. */
  const used = new Map<string, number>();
  return titles.findIndex((title) => {
    const name = title.trim().toLowerCase().replace(/[^\p{L}\p{M}\p{N}\p{Pc}\- ]/gu, "").replaceAll(" ", "-");
    let own = name;
    while (used.has(own)) {
      const count = used.get(name)! + 1;
      used.set(name, count);
      own = `${name}-${count}`;
    }
    used.set(own, 0);
    return own === heading.toLowerCase();
  });
}

/** 링크가 가리키는 파일과 줄이다. 웹 주소, 다른 프로토콜, 네트워크 경로, 글 안의 위치는 null 이다. */
export function answerFile(href: string | undefined): AnswerFile | null {
  const [address = "", fragment = ""] = (href ?? "").split("#", 2);
  let path = decoded(address.replace(/^file:\/\/(?=\/)/i, ""));
  const position = /:(\d+)(?::\d+)?$/.exec(path);
  if (position) path = path.slice(0, position.index);
  path = path.replace(/^\/(?=[A-Za-z]:[\\/])/, "");
  if (path === "" || path.startsWith("?") || /^[\\/]{2}/.test(path) || /^[a-z][a-z\d+.-]+:/i.test(path)) return null;
  const line = Number(position?.[1] ?? /^L(\d+)/.exec(fragment)?.[1] ?? 0);
  return { path, line: line > 0 ? line : null, ...(line === 0 && fragment !== "" && { heading: decoded(fragment) }) };
}

function decoded(text: string): string {
  try { return decodeURIComponent(text); } catch { return text; } // 이름에 `%` 가 있는 파일이다.
}

/** 코드로 적은 글이 파일의 이름이면 그 이름과 줄이다: `src/app.ts`, `App.tsx:12`, `a.rs:3-9`, `C:/work/app`. 그런 것이 있는지는 모른다. */
export function writtenFile(code: string): AnswerFile | null {
  if (/^[\\/]{2}/.test(code)) return null;
  const [, path, line] = /^((?:(?:[A-Za-z]:[\\/]|\/[^/]+\/)[^:*?"<>|\n]*|[^\s:*?"<>|]*)\.[A-Za-z][A-Za-z0-9]{0,9})(?::([1-9]\d*)(?:[:-]\d+)?)?$/.exec(code) ?? [];
  if (path) return { path, line: line ? Number(line) : null };
  // 절대 경로는 폴더일 수 있다.
  return /^(?:[A-Za-z]:[\\/]|\/[^/]+\/)[^:*?"<>|\n]+$/.test(code) ? { path: code, line: null } : null;
}

/** 코드로 적은 글이 커밋의 해시인가이다. 그런 커밋이 있는지는 모른다. */
export const writtenCommit = (code: string): string | null => /^[0-9a-f]{7,40}$/.test(code) ? code : null;

const FIND_LIMIT = 200;
const known = new Map<string, { found: Promise<string | null>; moment: unknown }>();
const waiting = new Map<string, { name: string; done(path: string | null): void }[]>();

/**
 * 한 번에 그린 이름을 모아서 묻는다. `moment` 가 바뀌면 다시 묻는다: 모델은 만들 파일의 이름을 먼저 적고 만들며, 파일을 옮기기도
 * 한다.
 */
export function findWrittenFile({ folder, files, moment }: { folder: string; files: Pick<AnswerFiles, "find">; moment?: unknown }, name: string): Promise<string | null> {
  const key = `${folder}\0${name}`;
  const before = known.get(key);
  if (before && before.moment === moment) return before.found;
  const found = new Promise<string | null>((done) => {
    const asked = waiting.get(folder) ?? [];
    asked.push({ name, done });
    if (asked.length > 1) return;
    waiting.set(folder, asked);
    queueMicrotask(() => {
      waiting.delete(folder);
      for (let start = 0; start < asked.length; start += FIND_LIMIT) {
        const part = asked.slice(start, start + FIND_LIMIT);
        files.find(folder, part.map((one) => one.name)).then((paths) => part.forEach((one, index) => one.done(paths[index] ?? null)), () => part.forEach((one) => one.done(null)));
      }
    });
  });
  known.set(key, { found, moment });
  return found;
}
