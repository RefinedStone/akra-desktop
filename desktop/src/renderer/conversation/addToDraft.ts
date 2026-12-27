// 고른 글을 화면에 있는 대화의 초안 뒤에 붙인다 (#2842). 보내지 않는다.
import { CLAUDE_HOST } from "../session/desktopSession";
import { remoteHostStore, useDesktopStore } from "../session/desktopStore";
import { showsClaude } from "../session/localConversation";
import { HOME_DRAFT, setDraft, setFileList, useUiStore } from "../session/uiStore";
import { remoteComposerKey } from "./composerAction";
import { handoffText } from "./fileAttachment";
import { changeImages, useImageDrafts } from "./imageAttachments";
import { threadDraftKey } from "./threadDraftKey";

/**
 * 입력창으로 간다. 최대화한 패널은 대화를 가리므로 되돌린다. 좁은 창에서는 변경 패널이 대화를 덮는다. 그때는 나란히 놓아서 붙인 글이 보이게 한다. 대화를 보려고 숨긴 패널은
 * 다시 열지 않는다. `isCurrent` 는 다음 프레임에도 같은 대화를 보는지 답한다.
 */
export function focusComposer(isCurrent: () => boolean = () => true): void {
  const { panel, reviewLayout } = useUiStore.getState();
  useUiStore.setState({ panelMaximized: false });
  if (panel === "review" && reviewLayout === "auto") useUiStore.setState({ reviewLayout: "split" });
  requestAnimationFrame(() => {
    if (isCurrent()) document.querySelector<HTMLTextAreaElement>('[data-testid="composer-input"]')?.focus();
  });
}

/** 쓰던 글과 이미지를 새 대화로 옮긴다. 줄에 단 의견은 앞의 대화에 묶여 있으므로 글로 바꾸어 옮긴다. 로컬 대화의 이미지는 글과 다른 키에 있다. */
export function moveDraft(from: string, to: string, imagesFrom = from): void {
  const images = useImageDrafts.getState().images[imagesFrom] ?? [];
  const { drafts: { [from]: draft = "" }, fileLists: { [from]: files = [] } } = useUiStore.getState();
  const included = files.some((file) => file.included);
  setDraft(to, included ? handoffText(draft, files) : draft);
  changeImages(to, () => images);
  changeImages(imagesFrom, () => []);
  // 새 자리에 저장하지 못했으면 앱을 다시 열 때 돌아올 글을 남긴다.
  if (useUiStore.getState().memoryOnly[to]) return;
  setDraft(from, "");
  if (included) setFileList(from, files.filter((file) => !file.included));
}

/** 붙인 뒤에 입력창으로 간다. 새 스레드 화면이면 그 초안에 붙인다. 열린 대화가 없으면 아무것도 하지 않는다. */
export function addToDraft(append: (draft: string, text: string) => string, text: string, isCurrent?: () => boolean): void {
  const claude = showsClaude(useUiStore.getState()) ? remoteHostStore(CLAUDE_HOST).getState() : null;
  const threadId = (claude ?? useDesktopStore.getState()).openThreadId;
  const home = useUiStore.getState().view === "home";
  if (!threadId && !home) return;
  const key = home || !threadId ? HOME_DRAFT : claude ? remoteComposerKey(claude.connection?.endpoint ?? "", CLAUDE_HOST, threadId) : threadDraftKey(threadId);
  setDraft(key, append(useUiStore.getState().drafts[key] ?? "", text));
  focusComposer(isCurrent);
}
