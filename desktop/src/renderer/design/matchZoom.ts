/** `body` 에 그리는 메뉴를 누른 단추와 같은 배율로 둔다. 메뉴에 적는 화면 좌표는 돌려주는 값으로 나눈다. */
export function matchZoom(menu: HTMLElement, opener: Element): number {
  const zoom = opener.currentCSSZoom || 1;
  menu.style.setProperty("zoom", String(zoom));
  menu.style.setProperty("--area-zoom", String(zoom));
  return zoom;
}
