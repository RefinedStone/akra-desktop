// 대화의 답이 가리킨 이 PC 의 파일이다. 모델은 보고서, 영상, 그림을 답의 링크로 준다. 읽은 턴에서만 찾는다.
import remarkGfm from "remark-gfm";
import remarkParse from "remark-parse";
import { unified } from "unified";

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

/** 답을 그리는 `Markdown` 과 같은 해석이다. */
const ANSWER = unified().use(remarkParse).use(remarkGfm);
type Root = ReturnType<typeof ANSWER.parse>;
type Node = Root | Root["children"][number];

/** 링크 안의 그림은 링크의 글이므로 따로 세지 않는다. */
const withInner = (node: Node): Node[] =>
  [node, ...("children" in node && node.type !== "link" && node.type !== "linkReference" ? node.children.flatMap(withInner) : [])];

const textOf = (node: Node): string =>
  "value" in node ? node.value : "alt" in node ? node.alt ?? "" : "children" in node ? node.children.map(textOf).join("") : "";

function linksOf(text: string): { url: string | undefined; label: string }[] {
  const nodes = withInner(ANSWER.parse(text));
  const target = (identifier: string) => nodes.find((node) => node.type === "definition" && node.identifier === identifier);
  return nodes.flatMap((node) => {
    if (node.type === "link" || node.type === "image") return [{ url: node.url, label: textOf(node) }];
    if (node.type !== "linkReference" && node.type !== "imageReference") return [];
    const definition = target(node.identifier);
    return definition?.type === "definition" ? [{ url: definition.url, label: textOf(node) }] : [];
  });
}

/** 끝난 턴은 바뀌지 않는다. */
const known = new WeakMap<TurnView, readonly Omit<ThreadFile, "place">[]>();

function filesOf(turn: TurnView): readonly Omit<ThreadFile, "place">[] {
  if (turn.status === "inProgress") return [];
  const before = known.get(turn);
  if (before) return before;
  const files = turn.items.flatMap((item) => item.type !== "agentMessage" || item.phase === "commentary" ? []
    : linksOf(item.text).flatMap(({ url, label }) => {
      const file = answerFile(url);
      // 줄을 가리키는 링크는 고친 코드이다. 그것은 변경 패널이 보인다.
      return file && file.line === null ? [{ file, label: label.trim() }] : [];
    }));
  known.set(turn, files);
  return files;
}

/** 파일을 여는 쪽(`path.resolve`)과 같이 `.`, `..`, 겹친 구분자를 없앤 절대 경로이다. */
function plainPath(path: string): string {
  const [root = "", ...parts] = path.split("/");
  const kept: string[] = [];
  for (const part of parts) {
    if (part === "..") kept.pop();
    else if (part !== "" && part !== ".") kept.push(part);
  }
  return [root, ...kept].join("/");
}

/** 최근에 말한 파일이 먼저이다. 여러 번 말한 파일은 마지막 것만 둔다. */
export function threadFiles(turns: readonly TurnView[], folder: string): ThreadFile[] {
  const files = new Map<string, ThreadFile>();
  for (const turn of turns.toReversed()) {
    for (const { file, label } of filesOf(turn)) {
      const full = plainPath(fullPath(folder, file.path).replaceAll("\\", "/"));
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
