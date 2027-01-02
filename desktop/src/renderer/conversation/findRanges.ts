// 화면에 그려진 글에서 찾는다. 대화와 문서가 함께 쓴다.
import { matchRanges, oneLine } from "./find";

/** 한 덩어리의 글을 담는 요소이다. 굵은 글, 코드, 링크는 그 안에서 노드를 나눌 뿐이다. */
const TEXT_BLOCK = "p, li, h1, h2, h3, h4, h5, h6, th, td, pre, div";

/** `parts` 의 글에서 `needle` 이 있는 자리이다. 여러 노드에 걸쳐도 찾는다. 그 안에 든 단추의 글은 뺀다. */
export function findRanges(parts: Iterable<Element>, needle: string): Range[] {
  const ranges: Range[] = [];
  let nodes: Node[] = [];
  const search = () => {
    const text = oneLine(nodes.map((node) => node.nodeValue).join(""));
    if (text.toLowerCase().includes(needle)) {
      for (const { start, end } of matchRanges(text, needle)) {
        const range = document.createRange();
        let from = 0;
        for (const node of nodes) {
          const to = from + node.nodeValue!.length;
          if (start >= from && start < to) range.setStart(node, start - from);
          if (end > from && end <= to) range.setEnd(node, end - from);
          from = to;
        }
        ranges.push(range);
      }
    }
    nodes = [];
  };
  for (const part of parts) {
    const walker = document.createTreeWalker(part, NodeFilter.SHOW_TEXT);
    let block: Element | null | undefined;
    for (let node = walker.nextNode(); node; node = walker.nextNode()) {
      if (part.contains(node.parentElement?.closest("button") ?? null)) continue;
      const own = node.parentElement?.closest(TEXT_BLOCK);
      if (own !== block) search();
      block = own;
      nodes.push(node);
    }
    search();
  }
  return ranges;
}

/** 찾은 글이 넓은 표나 긴 명령의 옆이나 아래에 숨어 있으면 그 안을 스크롤해서 보인다. */
export function showInside(range: Range, root: HTMLElement): void {
  for (let box = range.startContainer.parentElement; box && box !== root; box = box.parentElement) {
    const { overflowX, overflowY } = getComputedStyle(box);
    const found = range.getBoundingClientRect(), view = box.getBoundingClientRect();
    if (box.scrollHeight > box.clientHeight && overflowY === "auto" && (found.top < view.top || found.bottom > view.bottom)) box.scrollTop += (found.top - view.top - (view.height - found.height) / 2) / box.currentCSSZoom;
    if (box.scrollWidth <= box.clientWidth || overflowX !== "auto") continue;
    // 가운데에 둔다. 상자보다 넓은 글은 왼쪽 끝을 맞춘다.
    if (found.left < view.left || found.right > view.right) box.scrollLeft += (found.left - view.left - Math.max(0, (view.width - found.width) / 2)) / box.currentCSSZoom;
  }
}
