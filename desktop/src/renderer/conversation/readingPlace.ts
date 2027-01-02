// 대화에서 읽던 자리이다. 패널이나 사이드바를 열면 대화의 너비가 바뀌고 모든 턴의 높이가 달라진다. 스크롤의 숫자로는 읽던 글을 찾지
// 못하므로, 화면의 위쪽 끝에 있는 문단을 기억한다. 턴은 다시 그려질 수 있어서 요소가 아니라 턴과 문단의 글을 적는다.
const BLOCKS = "p, pre, li, tr, h1, h2, h3, h4, .user-message";

export interface ReadingPlace {
  turnId: string;
  /** 턴 안에서 문단의 순번이다. 과정을 접거나 펴면 바뀌므로 같은 글이 여럿일 때와 글이 바뀌었을 때만 쓴다. null 은 턴의 처음이다. */
  block: number | null;
  text: string;
  /** 대화의 위쪽 끝에서 문단까지의 거리이다 (화면의 px). */
  top: number;
}

const blocksOf = (row: Element) => [...row.querySelectorAll(BLOCKS)];

/** 화면에 처음이 보이는 첫 문단이다. 화면보다 긴 문단을 읽고 있으면 그 문단이다. */
export function readingPlaceOf(box: HTMLElement): ReadingPlace | null {
  const { top: view, bottom } = box.getBoundingClientRect();
  const rows = [...box.querySelectorAll(".turn-row")].flatMap((row) => {
    const turnId = row.querySelector<HTMLElement>("[data-turn-id]")?.dataset.turnId, rect = row.getBoundingClientRect();
    return turnId !== undefined && rect.bottom > view && rect.top < bottom ? [{ row, turnId, top: rect.top - view }] : [];
  });
  const shown = rows.flatMap(({ row, turnId }) => blocksOf(row).flatMap((element, block) => {
    const rect = element.getBoundingClientRect();
    return rect.height > 0 && rect.bottom > view && rect.top < bottom ? [{ element, place: { turnId, block, text: element.textContent, top: rect.top - view } }] : [];
  }));
  // 작업의 줄은 접히면 사라진다. 요청과 답의 글이 보이면 그것을 고른다.
  const said = shown.filter(({ element }) => !element.closest(".activity"));
  const places = (said.length > 0 ? said : shown).map(({ place }) => place);
  return places.find(({ top }) => top >= 0) ?? places.at(-1) ?? (rows[0] ? { turnId: rows[0].turnId, block: null, text: "", top: rows[0].top } : null);
}

export function rectOfPlace(box: HTMLElement, place: ReadingPlace): DOMRect | undefined {
  const row = box.querySelector(`[data-turn-id="${CSS.escape(place.turnId)}"]`)?.closest(".turn-row");
  if (!row || place.block === null) return row?.getBoundingClientRect();
  const blocks = blocksOf(row), same = blocks[place.block];
  return (same?.textContent === place.text ? same : blocks.find(({ textContent }) => textContent === place.text) ?? same)?.getBoundingClientRect();
}
