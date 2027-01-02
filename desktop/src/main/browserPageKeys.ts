// 브라우저 패널의 페이지에서 쓰는 글쇠이다. 페이지에서 누른 글쇠는 앱 화면에 오지 않고, 앱 메뉴의 Ctrl+W 는 창을 닫는다.
import type { Input } from "electron";

export type PageKeyAction = "reload" | "back" | "forward" | "close";

/** macOS 의 Option+화살표는 낱말로 옮기는 글쇠이므로 받지 않는다. */
export function pageKeyAction({ type, code, control, meta, alt, shift }: Pick<Input, "type" | "code" | "control" | "meta" | "alt" | "shift">, mac: boolean): PageKeyAction | null {
  if (type !== "keyDown" || shift) return null;
  if (control || meta) return code === "KeyW" && !alt && meta === mac && control === !mac ? "close" : null;
  if (alt) return mac ? null : code === "ArrowLeft" ? "back" : code === "ArrowRight" ? "forward" : null;
  return code === "F5" ? "reload" : null;
}
