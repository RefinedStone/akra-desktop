// 대화의 답이 가리킨 이 PC 의 파일이다. Codex 는 보고서, 영상, 그림을 답의 링크로 주고, Claude 는 이름을 코드로 적는다. 읽은 턴에서만 찾는다.
import { isMedia } from "../../shared/answerMedia";
import { t } from "../../shared/i18n";
import { type AnswerFile, answerFile, fullPath, writtenFile } from "../conversation/answerFile";
import { ANSWER, type AnswerNode as Node } from "../conversation/answerMarkdown";
import type { TurnView } from "../conversation/transcript";

export interface ThreadFile {
  file: AnswerFile;
  /** 모델이 링크에 쓴 글이다. 코드로 적은 이름이면 파일의 이름이다. */
  label: string;
  /** 폴더 하나와 파일 이름이다. 이름이 같은 파일(`report.md`)을 구별한다. */
  place: string;
}

/** 링크 안의 그림은 링크의 글이므로 따로 세지 않는다. */
const withInner = (node: Node): Node[] =>
  [node, ...("children" in node && node.type !== "link" && node.type !== "linkReference" ? node.children.flatMap(withInner) : [])];

const textOf = (node: Node): string =>
  "value" in node ? node.value : "alt" in node ? node.alt ?? "" : "children" in node ? node.children.map(textOf).join("") : "";

/** `written` 은 답이 코드로 적은 이름이다. 그 파일이 있는지는 아직 모른다. */
type Mention = Omit<ThreadFile, "place"> & { written?: true };

function mentionsOf(text: string): Mention[] {
  const nodes = withInner(ANSWER.parse(text));
  const target = (identifier: string) => nodes.find((node) => node.type === "definition" && node.identifier === identifier);
  // 줄을 가리키면 고친 코드이다. 그것은 변경 패널이 보인다.
  const mention = (file: AnswerFile | null, label: string): Mention[] => file && file.line === null ? [{ file, label: label.trim() }] : [];
  return nodes.flatMap((node) => {
    if (node.type === "inlineCode") {
      const file = writtenFile(node.value);
      // 코드 파일의 이름은 설명에 자주 나온다. 사람이 여는 문서와 그림만 모은다.
      return file && kindOf(file.path) !== OTHER ? mention(file, "").map((each) => ({ ...each, written: true })) : [];
    }
    if (node.type === "link" || node.type === "image") return mention(answerFile(node.url), textOf(node));
    if (node.type !== "linkReference" && node.type !== "imageReference") return [];
    const definition = target(node.identifier);
    return definition?.type === "definition" ? mention(answerFile(definition.url), textOf(node)) : [];
  });
}

/** 끝난 턴은 바뀌지 않는다. */
const known = new WeakMap<TurnView, readonly Mention[]>();

function filesOf(turn: TurnView): readonly Mention[] {
  if (turn.status === "inProgress") return [];
  const before = known.get(turn);
  if (before) return before;
  const files = turn.items.flatMap((item) => item.type !== "agentMessage" || item.phase === "commentary" ? [] : mentionsOf(item.text));
  known.set(turn, files);
  return files;
}

/** 코드로 적은 이름이다. 파일이 있는지 찾은 뒤에 `threadFiles` 에 준다. */
export function writtenNames(turns: readonly TurnView[]): string[] {
  return [...new Set(turns.flatMap(filesOf).flatMap(({ file, written }) => written ? [file.path] : []))];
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

/** 최근에 말한 파일이 먼저이다. 여러 번 말한 파일은 마지막 것만 둔다. `written` 은 코드로 적은 이름마다 찾은 파일의 경로이다. */
export function threadFiles(turns: readonly TurnView[], folder: string, written: ReadonlyMap<string, string>): ThreadFile[] {
  const files = new Map<string, ThreadFile>();
  for (const turn of turns.toReversed()) {
    for (const { file: said, label, written: code } of filesOf(turn)) {
      const path = code ? written.get(said.path) : said.path;
      if (path === undefined) continue;
      const file = { path, line: null };
      const full = plainPath(fullPath(folder, file.path).replaceAll("\\", "/"));
      const key = /^[A-Za-z]:/.test(full) ? full.toLowerCase() : full;
      const place = full.split("/").slice(-2).join("/");
      if (!files.has(key)) files.set(key, { file, label: label || full.split("/").at(-1)!, place });
    }
  }
  return [...files.values()];
}

const OTHER = t("work.otherFiles");
const KINDS: readonly { name: string; has(path: string): boolean }[] = [
  { name: t("work.fileDocuments"), has: (path) => /\.(md|markdown|html?|pdf|docx?|pptx?|xlsx?|csv|txt)$/i.test(path) },
  { name: t("work.fileMedia"), has: isMedia },
  { name: t("work.filePictures"), has: (path) => /\.(png|jpe?g|gif|webp|svg)$/i.test(path) },
  { name: OTHER, has: () => true },
];
const kindOf = (path: string): string => KINDS.find(({ has }) => has(path))!.name;

export function filesByKind(files: readonly ThreadFile[]): { name: string; files: ThreadFile[] }[] {
  const groups = KINDS.map(({ name }) => ({ name, files: [] as ThreadFile[] }));
  for (const file of files) groups.find(({ name }) => name === kindOf(file.file.path))!.files.push(file);
  return groups.filter((group) => group.files.length > 0);
}
