import { t } from "../../shared/i18n";
import { toast } from "../session/uiStore";

/** 글을 클립보드에 넣고 결과를 알린다. */
export function copyText(text: string, done: string, run?: () => void, label?: string): void {
  navigator.clipboard.writeText(text).then(
    () => toast(done, run, label),
    () => toast(t("conversation.copyFailed")),
  );
}
