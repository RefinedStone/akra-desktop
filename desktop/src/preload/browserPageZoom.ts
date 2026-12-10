// This isolated preload exposes no API to the remote page.
import { ipcRenderer } from "electron";

import { BROWSER_PAGE_WHEEL_ZOOM, WHEEL_ZOOM_STEP_PX } from "../shared/zoom";

// Only this preload needs DOM globals. Keep its types out of the Electron main process.
interface PageWheelEvent {
  readonly isTrusted: boolean;
  readonly cancelable: boolean;
  readonly metaKey: boolean;
  readonly deltaMode: number;
  readonly deltaY: number;
  preventDefault(): void;
}

declare const window: {
  addEventListener(type: "wheel", listener: (event: PageWheelEvent) => void, options: { capture: boolean; passive: boolean }): void;
};

const DOM_DELTA_PIXEL = 0;
let travelled = 0;
window.addEventListener("wheel", (event) => {
  // Electron already handles its native zoom gesture. Command+wheel can arrive as ordinary scrolling.
  if (!event.isTrusted) return;
  if (!event.cancelable || !event.metaKey) {
    travelled = 0;
    return;
  }
  if (!event.deltaY) return;
  event.preventDefault();
  if (event.deltaMode === DOM_DELTA_PIXEL) {
    travelled += event.deltaY;
    if (Math.abs(travelled) < WHEEL_ZOOM_STEP_PX) return;
  } else {
    travelled = event.deltaY;
  }
  ipcRenderer.send(BROWSER_PAGE_WHEEL_ZOOM, travelled < 0 ? "in" : "out");
  travelled = 0;
}, { capture: true, passive: false });
