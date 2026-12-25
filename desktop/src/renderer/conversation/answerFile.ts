// 답의 파일 링크이다. Codex 는 고친 파일을 `[App.tsx](/경로/App.tsx:12)` 처럼 적는다. 이 파일은 화면 저장소를 읽지 않는다.
import { createContext } from "react";

export interface AnswerFile {
  /** 절대 경로이거나 대화의 작업 폴더에서 시작하는 경로이다. */
  path: string;
  line: number | null;
}

/** 이 대화의 파일을 여는 일이다. 파일이 이 PC 에 없는 곳(원격 대화, dot, 이슈 본문)에서는 null 이다. */
export const OpenAnswerFileContext = createContext<((file: AnswerFile) => void) | null>(null);

/** 링크가 가리키는 파일과 줄이다. 웹 주소, 다른 프로토콜, 네트워크 경로, 글 안의 위치는 null 이다. */
export function answerFile(href: string | undefined): AnswerFile | null {
  const [address = "", fragment = ""] = (href ?? "").split("#", 2);
  let path = address.replace(/^file:\/\/(?=\/)/i, "");
  try { path = decodeURIComponent(path); } catch { /* 이름에 `%` 가 있는 파일이다. */ }
  const position = /:(\d+)(?::\d+)?$/.exec(path);
  if (position) path = path.slice(0, position.index);
  path = path.replace(/^\/(?=[A-Za-z]:[\\/])/, "");
  if (path === "" || path.startsWith("?") || /^[\\/]{2}/.test(path) || /^[a-z][a-z\d+.-]+:/i.test(path)) return null;
  const line = Number(position?.[1] ?? /^L(\d+)/.exec(fragment)?.[1] ?? 0);
  return { path, line: line > 0 ? line : null };
}
