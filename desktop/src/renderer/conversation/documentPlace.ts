// 문서 패널에서 읽던 자리이다. 패널을 닫거나 다른 탭, 문서, 대화에 갔다 오면 문서를 새로 그린다. 그림의 높이는 늦게 알 수 있어서
// 스크롤의 숫자가 아니라 화면의 위쪽 끝에 있는 문단을 기억한다. 창의 메모리에만 둔다.
interface DocumentPlace {
  /** 문서에서 문단의 순번이다. */
  readonly block: number;
  readonly text: string;
  /** 바로 앞 문단의 글이다. 문서가 바뀌었고 같은 글이 여럿이면 앞 문단도 같은 것을 고른다. */
  readonly before: string | undefined;
  /** 문서 상자의 위쪽 끝에서 문단까지의 거리이다 (화면의 px). */
  readonly top: number;
}

const places = new Map<string, DocumentPlace>();
const BLOCKS = "p, pre, li, tr, h1, h2, h3, h4, h5, h6";
/** 가장 안쪽의 문단이다. 목록을 담은 항목은 화면보다 길 수 있어서 읽던 줄을 말하지 못한다. */
const blocksOf = (box: HTMLElement) => [...box.querySelectorAll(BLOCKS)].filter((block) => !block.querySelector(BLOCKS));
const distance = (box: HTMLElement, block: Element) => block.getBoundingClientRect().top - box.getBoundingClientRect().top;

export function rememberPlace(document: string, box: HTMLElement): void {
  const view = box.getBoundingClientRect().top, blocks = blocksOf(box);
  const block = box.scrollTop > 0 ? blocks.findIndex((each) => each.getBoundingClientRect().bottom > view) : -1;
  if (block < 0) places.delete(document);
  else places.set(document, { block, text: blocks[block]!.textContent, before: blocks[block - 1]?.textContent, top: distance(box, blocks[block]!) });
}

export function returnToPlace(document: string, box: HTMLElement): void {
  const place = places.get(document);
  if (!place) return;
  const blocks = blocksOf(box);
  const same = blocks.flatMap(({ textContent }, block) => textContent === place.text
    ? [{ block, moved: (blocks[block - 1]?.textContent === place.before ? 0 : blocks.length) + Math.abs(block - place.block) }] : []);
  const block = blocks[same.sort((left, right) => left.moved - right.moved)[0]?.block ?? place.block];
  if (block) box.scrollTop += (distance(box, block) - place.top) / box.currentCSSZoom;
}
