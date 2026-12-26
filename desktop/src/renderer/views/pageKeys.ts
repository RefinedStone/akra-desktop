// 보낸 뒤에도 포커스는 입력창에 있다. 거기에서 누른 PageUp 과 PageDown 은 그 대화를 넘긴다.

/** 한 번에 넘기는 화면의 비율이다. 읽던 줄이 조금 남는다. */
const PAGE_STEP = 0.9;

export function scrollConversationByKey(event: KeyboardEvent): void {
  if ((event.key !== "PageUp" && event.key !== "PageDown") || event.defaultPrevented || event.ctrlKey || event.metaKey || event.altKey || event.shiftKey) return;
  // 조합하는 중에는 입력기가 후보를 넘기는 키이다.
  if (event.isComposing || event.keyCode === 229) return;
  const input = event.target;
  // 쓰던 글이 입력창 안에서 스크롤되면 그 글을 넘긴다.
  if (!(input instanceof HTMLTextAreaElement) || !input.closest(".composer") || input.scrollHeight > input.clientHeight + 1) return;
  // 스레드와 dot 의 대화가 함께 보일 수 있다. 입력창과 같은 칸의 대화만 넘긴다. dot 창에는 칸이 없다.
  const view = (input.closest("main, aside") ?? document).querySelector(".conversation");
  if (!view) return;
  event.preventDefault();
  view.scrollBy({ top: view.clientHeight * (event.key === "PageUp" ? -PAGE_STEP : PAGE_STEP) });
}
