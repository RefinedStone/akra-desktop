import type { Entry } from "..";
import type { design as ko } from "../ko/design";

export const design = {
  "design.previousPicture": "Previous picture (←)",
  "design.nextPicture": "Next picture (→)",
  "design.enlarge": "Enlarge",
  "design.actualSize": "Actual size",
  "design.fitWindow": "Fit to window",
  "design.resizeHint": "Drag or press ←/→ to change the width. Double-click to reset it.",
  "design.paneWidth": "Pane width",
} satisfies Record<keyof typeof ko, Entry>;
