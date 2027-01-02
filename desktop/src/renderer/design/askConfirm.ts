import { t } from "../../shared/i18n";

/**
 * 되돌릴 수 없거나 앱 밖에 보이는 일을 하기 전에 묻는다. `window.confirm` 대신 쓴다. 창이 열리면 포커스는 취소에 있다.
 * 답은 사람만 한다. 창은 `body` 에 붙어 화면 조작 도구의 구역 밖에 있고, 단추에 도구용 이름이 없다.
 */
export function askConfirm(message: string, action: string): Promise<boolean> {
  return new Promise((resolve) => {
    const dialog = document.createElement("dialog");
    dialog.className = "confirm-dialog";
    dialog.dataset.testid = "confirm";
    dialog.setAttribute("role", "alertdialog");
    dialog.setAttribute("aria-label", action);
    dialog.setAttribute("aria-describedby", "confirm-message");
    const text = document.createElement("p");
    text.id = "confirm-message";
    text.textContent = message;
    const actions = document.createElement("div");
    actions.className = "confirm-actions";
    const button = (label: string, className: string, answer: string) => {
      const item = document.createElement("button");
      item.type = "button";
      item.className = className;
      item.textContent = label;
      item.addEventListener("click", () => dialog.close(answer));
      return item;
    };
    actions.append(button(t("common.cancel"), "button", ""), button(action, "button primary", "yes"));
    dialog.append(text, actions);
    dialog.addEventListener("close", () => {
      dialog.remove();
      resolve(dialog.returnValue === "yes");
    });
    document.body.append(dialog);
    dialog.showModal();
  });
}
