// 답을 그리는 `Markdown` 과 같은 해석이다. 화면을 그리지 않고 답의 글과 링크를 읽을 때 쓴다.
import remarkGfm from "remark-gfm";
import remarkParse from "remark-parse";
import { unified } from "unified";
import { koreanEmphasis } from "./koreanEmphasis";

export const ANSWER = unified().use(remarkParse).use(remarkGfm).use(koreanEmphasis);
type Root = ReturnType<typeof ANSWER.parse>;
export type AnswerNode = Root | Root["children"][number];

/** 한 덩어리로 그리는 글이다. 이 밖의 노드는 이것들을 담는다. */
const BLOCKS = new Set(["paragraph", "heading", "tableCell", "code", "html"]);

/** 그림은 `MarkdownImage` 가 보이는 이름으로 찾는다. 그린 그림에는 글이 없지만 그 답으로 갈 수 있다. */
const inlineText = (node: AnswerNode): string =>
  "value" in node ? node.value : node.type === "break" ? "\n"
    : node.type === "image" ? node.alt || (node.url.split(/[\\/]/).at(-1) ?? "") : node.type === "imageReference" ? node.alt ?? ""
    : "children" in node ? node.children.map(inlineText).join("") : "";

/** 화면에 보이는 답의 덩어리(문단, 제목, 표의 칸, 코드)이다. 굵은 글이나 링크의 문법 글자는 없다. */
export function shownBlocks(markdown: string): string[] {
  const walk = (node: AnswerNode): string[] => BLOCKS.has(node.type) ? [inlineText(node)] : "children" in node ? node.children.flatMap(walk) : [];
  return walk(ANSWER.parse(markdown));
}
