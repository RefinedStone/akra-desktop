// 변경 패널에서 보던 자리이다. 패널을 닫거나 다른 탭과 다른 대화에 갔다 오면 패널을 새로 그린다. 펼친 파일과 화면의 자리를 폴더마다
// 기억한다. 창의 메모리에만 둔다.
interface ReviewPlace {
  readonly opened: ReadonlySet<string>;
  readonly scroll: ReviewScroll;
}
interface ReviewScroll {
  /** 화면의 위쪽 끝에 있는 파일과, 패널의 위쪽 끝에서 그 파일까지의 거리이다 (화면의 px). 맨 위를 보고 있었으면 null 이다. */
  readonly row: { readonly path: string; readonly top: number } | null;
  /** 긴 diff 는 상자 안에서 따로 스크롤한다. 파일마다 그 자리이다. */
  readonly lines: ReadonlyMap<string, number>;
}

export const reviewPlaces = new Map<string, ReviewPlace>();

/** 스크롤이 이만큼 멈추면 자리를 잰다. */
const REST_MS = 120;

function scrollOf(box: HTMLElement, rows: readonly HTMLElement[]): ReviewScroll {
  const view = box.getBoundingClientRect().top;
  const row = rows.find((each) => each.getBoundingClientRect().bottom > view) ?? rows.at(-1);
  return {
    row: row && box.scrollTop > 0 ? { path: row.dataset.gitPath!, top: row.getBoundingClientRect().top - view } : null,
    lines: new Map(rows.flatMap((each) => {
      const top = each.querySelector(".diff-lines")?.scrollTop;
      return top ? [[each.dataset.gitPath!, top] as const] : [];
    })),
  };
}

/** 목록을 `place` 의 자리에 두고, 떠날 때의 자리를 잰다. */
export function keepReviewScroll(list: HTMLElement, place: ReviewScroll | undefined): {
  /** 다른 곳으로 가므로 더 맞추지 않는다. */
  stop(): void;
  leave(): ReviewScroll;
} {
  const box = list.closest<HTMLElement>(".panel-body")!;
  const rows = () => [...list.querySelectorAll<HTMLElement>("[data-git-path]")];
  let seen = place ?? { row: null, lines: new Map<string, number>() }, timer = 0, keeping = place !== undefined;
  const measure = () => {
    // 맞추는 동안의 자리는 내용이 아직 오지 않은 자리이다. 패널이 가려져 있으면 마지막으로 잰 자리를 쓴다.
    if (!keeping && box.clientHeight > 0) seen = scrollOf(box, rows());
    return seen;
  };
  const rest = () => { window.clearTimeout(timer); timer = window.setTimeout(measure, REST_MS); };
  // 펼친 파일의 내용은 늦게 온다. 사람이 움직일 때까지 목록의 높이가 바뀔 때마다 맞춘다.
  const observer = new ResizeObserver(() => {
    if (!place || box.clientHeight === 0) return;
    for (const each of rows()) {
      const lines = each.querySelector(".diff-lines"), top = place.lines.get(each.dataset.gitPath!);
      if (lines && top !== undefined) lines.scrollTop = top;
    }
    const row = rows().find(({ dataset }) => dataset.gitPath === place.row?.path);
    if (row) box.scrollTop += (row.getBoundingClientRect().top - box.getBoundingClientRect().top - place.row!.top) / box.currentCSSZoom;
  });
  const stop = () => {
    keeping = false;
    observer.disconnect();
  };
  const inputs = ["wheel", "pointerdown", "keydown"] as const;
  for (const input of inputs) box.addEventListener(input, stop, { passive: true });
  // diff 안의 스크롤은 위로 전해지지 않는다.
  box.addEventListener("scroll", rest, { passive: true, capture: true });
  observer.observe(list);
  return {
    stop,
    leave() {
      observer.disconnect();
      window.clearTimeout(timer);
      box.removeEventListener("scroll", rest, { capture: true });
      for (const input of inputs) box.removeEventListener(input, stop);
      return measure();
    },
  };
}
