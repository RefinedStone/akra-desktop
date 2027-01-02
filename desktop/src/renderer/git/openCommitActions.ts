import { t } from "../../shared/i18n";
import { toast } from "../session/uiStore";

export const SHOW_COMMIT_ACTIONS = "akra:show-commit-actions";

export function openCommitActions(): void {
  if (window.dispatchEvent(new Event(SHOW_COMMIT_ACTIONS, { cancelable: true }))) {
    toast(t("git.chooseCommit"));
  }
}
