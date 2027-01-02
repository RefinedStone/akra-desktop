// 앱의 확인 창(`askConfirm`)이 뜨면 바로 승낙한다. 돌려주는 배열에 물은 글이 순서대로 쌓인다.
export async function acceptConfirms(page) {
  const messages = [];
  await page.exposeFunction("akraTestConfirm", (message) => { messages.push(message); });
  const watch = () => new MutationObserver(() => {
    const dialog = document.querySelector('[data-testid="confirm"][open]');
    if (!dialog) return;
    window.akraTestConfirm(dialog.querySelector("p").textContent);
    dialog.querySelector("button.primary").click();
  }).observe(document, { childList: true, subtree: true });
  await page.addInitScript(watch);
  await page.evaluate(watch);
  return messages;
}
