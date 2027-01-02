import { locale, t } from "../../shared/i18n";
import { toast } from "../session/uiStore";

/** 브라우저는 길이 제한을 넘친 글을 말없이 자르고, 글을 쓰는 칸에 붙여 넣은 그림을 말없이 버린다. 그 까닭을 알린다. */
export function watchPastes(): () => void {
  const listener = (event: ClipboardEvent) => {
    const field = event.target;
    // 입력창처럼 스스로 받은 붙여넣기는 여기까지 오지 않거나 기본 동작을 막는다.
    if (event.defaultPrevented || !(field instanceof HTMLTextAreaElement || field instanceof HTMLInputElement) || field.readOnly) return;
    const pasted = (event.clipboardData?.getData("text/plain") ?? "").replaceAll("\r\n", "\n");
    // 한 줄 칸은 끝의 줄바꿈을 넣지 않는다.
    const text = field instanceof HTMLInputElement ? pasted.replace(/\n+$/, "") : pasted;
    if (!text) {
      if (event.clipboardData?.files.length) toast(t("views.pasteTextOnly"));
      return;
    }
    const replaced = (field.selectionEnd ?? 0) - (field.selectionStart ?? 0);
    // 처음부터 제한보다 긴 글이 있던 칸에는 하나도 들어가지 않는다.
    const cut = Math.min(text.length, field.value.length - replaced + text.length - field.maxLength);
    if (field.maxLength >= 0 && cut > 0) toast(t("views.pasteCut", { limit: field.maxLength.toLocaleString(locale()), count: cut.toLocaleString(locale()) }));
  };
  document.addEventListener("paste", listener);
  return () => document.removeEventListener("paste", listener);
}
