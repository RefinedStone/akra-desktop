// 대화의 답이 가리킨 이 PC 의 파일이다. 모델은 보고서, 영상, 그림을 답의 링크로 준다. 읽은 턴에서만 찾는다.
import { isMedia } from "../../shared/answerMedia";
import { type AnswerFile, answerFile, fullPath } from "../conversation/answerFile";
import type { TurnView } from "../conversation/transcript";

export interface ThreadFile {
  file: AnswerFile;
  /** 모델이 링크에 쓴 글이다. */
  label: string;
  /** 폴더 하나와 파일 이름이다. 이름이 같은 파일(`report.md`)을 구별한다. */
  place: string;
}

const CODE = /^(`{3,}|~{3,})[^\n]*\n[\s\S]*?^\1[^\n]*$|`[^`\n]*`/gm;
const LINK = /\[([^\]\n]*)\]\((?:<([^>\n]+)>|([^)\s]+))\)/g;
/** 끝난 턴은 바뀌지 않는다. */
const known = new WeakMap<TurnView, readonly Omit<ThreadFile, "place">[]>();

function filesOf(turn: TurnView): readonly Omit<ThreadFile, "place">[] {
  if (turn.status === "inProgress") return [];
  const before = known.get(turn);
  if (before) return before;
  const files = turn.items.flatMap((item) => item.type !== "agentMessage" || item.phase === "commentary" ? []
    : [...item.text.replace(CODE, "").matchAll(LINK)].flatMap(([, label, bracketed, bare]) => {
      const file = answerFile(bracketed ?? bare);
      // 줄을 가리키는 링크는 고친 코드이다. 그것은 변경 패널이 보인다.
      return file && file.line === null ? [{ file, label: label!.replaceAll("*", "").trim() }] : [];
    }));
  known.set(turn, files);
  return files;
}

/** 최근에 말한 파일이 먼저이다. 여러 번 말한 파일은 마지막 것만 둔다. */
export function threadFiles(turns: readonly TurnView[], folder: string): ThreadFile[] {
  const files = new Map<string, ThreadFile>();
  for (const turn of turns.toReversed()) {
    for (const { file, label } of filesOf(turn)) {
      const full = fullPath(folder, file.path).replaceAll("\\", "/").replace(/\/$/, "");
      const key = /^[A-Za-z]:/.test(full) ? full.toLowerCase() : full;
      const place = full.split("/").slice(-2).join("/");
      if (!files.has(key)) files.set(key, { file, label: label || full.split("/").at(-1)!, place });
    }
  }
  return [...files.values()];
}

const KINDS: readonly { name: string; has(path: string): boolean }[] = [
  { name: "문서", has: (path) => /\.(md|markdown|html?|pdf|docx?|pptx?|xlsx?|csv|txt)$/i.test(path) },
  { name: "영상과 소리", has: isMedia },
  { name: "그림", has: (path) => /\.(png|jpe?g|gif|webp|svg)$/i.test(path) },
  { name: "그 밖의 파일", has: () => true },
];

export function filesByKind(files: readonly ThreadFile[]): { name: string; files: ThreadFile[] }[] {
  const groups = KINDS.map(({ name }) => ({ name, files: [] as ThreadFile[] }));
  for (const file of files) groups[KINDS.findIndex(({ has }) => has(file.file.path))]!.files.push(file);
  return groups.filter((group) => group.files.length > 0);
}
