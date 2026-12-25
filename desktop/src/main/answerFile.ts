// 답의 링크로 연 파일이다. 주소는 모델이 적은 것이므로 아무것도 실행하지 않는다: 글과 그림은 편집기에서 열고,
// 폴더와 나머지는 파일 관리자에서 보이기만 한다 (macOS 의 앱은 폴더이다).
import { stat } from "node:fs/promises";
import { isAbsolute, resolve } from "node:path";

import { requireDirectory } from "./gitStatus";

const NOT_FOR_EDITOR = /\.(pdf|docx?|xlsx?|pptx?|zip|7z|gz|tar|exe|msi|dll|lnk|mp[34]|mov|wav)$/i;

export interface AnswerFileTarget {
  target: string;
  editor: boolean;
  line: number | undefined;
}

export async function resolveAnswerFile(folder: unknown, path: unknown, line: unknown): Promise<AnswerFileTarget> {
  if (typeof path !== "string" || path === "" || path.includes("\0")) throw new Error("파일 경로가 아닙니다.");
  // 네트워크 경로는 있는지 묻기만 해도 그 서버에 이 PC 의 로그인 정보가 간다.
  if (/^[\\/]{2}/.test(path)) throw new Error("네트워크 폴더의 파일은 열지 않습니다.");
  // 작업 폴더는 사용자가 연 곳이라 네트워크(WSL 등)여도 된다. 상대 경로는 그 서버를 벗어나지 못한다.
  const target = isAbsolute(path) ? resolve(path) : resolve(await requireDirectory(folder), path);
  const info = await stat(target).catch(() => null);
  if (!info) throw new Error("이 PC 에 없는 파일입니다.");
  return {
    target,
    editor: info.isFile() && !NOT_FOR_EDITOR.test(target),
    line: typeof line === "number" && Number.isSafeInteger(line) && line > 0 ? line : undefined,
  };
}
