/** 탭 사이의 간격이다. `.panel-tab-items` 의 `gap` 과 같다. */
export const TAB_GAP_PX = 2;

/**
 * 폭에 들어가는 탭의 자리 번호이다 (plan 48 시안 C). 고른 탭은 늘 있다: 앞에서 들어가지 않으면 마지막 자리에 온다.
 * `more` 는 "+N" 단추의 폭이다. 모두 들어가면 그 단추가 없으므로 빼지 않는다.
 */
export function fittingTabs(widths: readonly number[], selected: number, room: number, more: number): number[] {
  const total = widths.reduce((sum, width) => sum + width + TAB_GAP_PX, -TAB_GAP_PX);
  if (total <= room) return widths.map((_, index) => index);
  let left = room - more - (selected >= 0 ? widths[selected]! + TAB_GAP_PX : 0);
  const shown: number[] = [];
  for (const [index, width] of widths.entries()) {
    if (index === selected) { shown.push(index); continue; }
    left -= width + TAB_GAP_PX;
    if (left < 0) break;
    shown.push(index);
  }
  return selected < 0 || shown.includes(selected) ? shown : [...shown, selected];
}
