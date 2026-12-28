import type { Entry } from "..";
import type { common as ko } from "../ko/common";

export const common = {
  "common.delete": "Delete",
} satisfies Record<keyof typeof ko, Entry>;
