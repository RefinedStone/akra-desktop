// 대화에서 고른 글을 입력창 초안에 붙이는 인용 형식이다 (#2842). 화면 모듈을 가져오지 않는다 (node 시험용).
import { t } from "../../shared/i18n";
import { worktreeOf } from "../git/gitGraph";

/** 고른 글을 Markdown 인용으로 바꾼다. 줄마다 `> ` 를 붙인다. */
export function quoteText(text: string): string {
  return text.replace(/\s+$/, "").split(/\r?\n/).map((line) => (line ? `> ${line}` : ">")).join("\n");
}

/** 기존 초안 뒤에 인용을 붙인다. 초안을 지우지 않는다. 인용 뒤에 빈 줄을 두어 바로 이어 쓸 수 있게 한다. */
export function appendQuote(draft: string, text: string): string {
  const quote = `${quoteText(text)}\n\n`;
  const kept = draft.replace(/\s+$/, "");
  return kept ? `${kept}\n\n${quote}` : quote;
}

/** 초안을 지우지 않고 그 뒤에 글을 붙인다. */
export function appendText(draft: string, text: string): string {
  if (!text) return draft;
  const kept = draft.replace(/\s+$/, "");
  return kept ? `${kept}\n\n${text}` : text;
}

/** 고른 글을 제목이 있는 코드 블록으로 붙인다. 글 안의 백틱보다 긴 울타리를 쓴다. 글이 없으면 제목만 붙인다. */
export function appendCode(title: string, language: string, draft: string, text: string): string {
  const longest = Math.max(2, ...(text.match(/`+/g) ?? []).map((run) => run.length));
  const fence = "`".repeat(longest + 1);
  const kept = draft.replace(/\s+$/, "");
  return `${kept && `${kept}\n\n`}${title}\n${text && `${fence}${language}\n${text.replace(/\s+$/, "")}\n${fence}\n`}\n`;
}

/** 터미널에서 고른 출력을 붙인다. */
export const appendTerminalOutput = (draft: string, text: string): string => appendCode(t("conversation.terminalOutput"), "", draft, text);

export function appendDraftQuote(draft: string, text: string): string {
  const separator = !draft || draft.endsWith("\n\n") ? "" : draft.endsWith("\n") ? "\n" : "\n\n";
  return draft + separator + quoteText(text) + "\n\n";
}

/** git 의 경로는 저장소의 맨 위 폴더에서 시작한다. 대화의 폴더 안이면 거기서 시작하는 경로를, 밖이면 전체 경로를 준다. */
export function quotedPath(own: string | null, root: string, path: string): string {
  const file = `${root.replaceAll("\\", "/")}/${path}`;
  return own && worktreeOf(file, [{ path: own }]) ? file.slice(own.replace(/[\\/]+$/, "").length + 1) : file;
}
