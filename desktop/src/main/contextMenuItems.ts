// 오른쪽 클릭 메뉴의 항목을 정한다 (plan 26 C1). Electron 의 `context-menu` 이벤트 값만 읽는다.
// 메뉴를 만드는 일은 main 이 한다. 여기는 무엇을 보일지만 정하므로 Electron 없이 시험한다.
import { t } from "../shared/i18n";

type EditRole = "cut" | "copy" | "paste" | "pasteAndMatchStyle" | "selectAll";

export type ContextItem =
  | { kind: "suggestion"; word: string }
  | { kind: "learn"; word: string }
  | { kind: "copyLink"; url: string }
  | { kind: "copyImage" }
  | { kind: "edit"; role: EditRole; label: string; enabled: boolean }
  | { kind: "separator" };

export interface ContextTarget {
  isEditable: boolean;
  selectionText: string;
  linkURL: string;
  /** 다 읽은 그림 위에서 눌렀다. */
  hasImageContents: boolean;
  misspelledWord: string;
  dictionarySuggestions: readonly string[];
  editFlags: { canCut: boolean; canCopy: boolean; canPaste: boolean; canSelectAll: boolean };
}

const MAX_SUGGESTIONS = 5;

function withoutEdgeSeparators(items: ContextItem[]): ContextItem[] {
  const kept = items.filter((item, index) => item.kind !== "separator" || (index > 0 && items[index - 1]?.kind !== "separator"));
  while (kept.at(-1)?.kind === "separator") kept.pop();
  return kept;
}

/** 보일 항목이 없으면 빈 목록이다. 그때는 메뉴를 띄우지 않는다. */
export function contextMenuItems(target: ContextTarget): ContextItem[] {
  const items: ContextItem[] = [];
  if (target.isEditable && target.misspelledWord) {
    for (const word of target.dictionarySuggestions.slice(0, MAX_SUGGESTIONS)) {
      items.push({ kind: "suggestion", word });
    }
    items.push({ kind: "learn", word: target.misspelledWord }, { kind: "separator" });
  }
  if (target.linkURL) {
    items.push({ kind: "copyLink", url: target.linkURL }, { kind: "separator" });
  }
  if (target.hasImageContents) items.push({ kind: "copyImage" }, { kind: "separator" });
  const flags = target.editFlags;
  if (target.isEditable) {
    items.push(
      { kind: "edit", role: "cut", label: t("main.cut"), enabled: flags.canCut },
      { kind: "edit", role: "copy", label: t("common.copy"), enabled: flags.canCopy },
      { kind: "edit", role: "paste", label: t("main.paste"), enabled: flags.canPaste },
      { kind: "edit", role: "pasteAndMatchStyle", label: t("main.pastePlain"), enabled: flags.canPaste },
      { kind: "separator" },
      { kind: "edit", role: "selectAll", label: t("main.selectAll"), enabled: flags.canSelectAll },
    );
  } else if (target.selectionText.trim().length > 0) {
    items.push({ kind: "edit", role: "copy", label: t("common.copy"), enabled: flags.canCopy });
  }
  return withoutEdgeSeparators(items);
}
