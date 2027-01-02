// 대화 전체를 밖으로 가져갈 Markdown 이다. 질문과 답만 쓴다. 명령, 생각, 일하는 동안 쓴 글은 넣지 않는다.
import { t } from "../../shared/i18n";
import type { Turn } from "../../shared/protocol/generated/v2/Turn";
import { type TurnBlock, turnBlocks, writtenText } from "./turnBlocks";

/** 사람이 보낸 글과, 글이 없는 첨부의 이름이다. 그림만 보낸 질문도 빈 글이 되지 않는다. */
function question(block: Extract<TurnBlock, { type: "user" }>): string {
  const files = block.attachments.flatMap((shown) => "pasted" in shown || ("note" in shown && shown.note) ? [] : ["image" in shown ? t("conversation.image") : shown.label]);
  return [writtenText(block), files.length > 0 && `(${files.join(", ")})`].filter(Boolean).join("\n\n");
}

function turnMarkdown({ items }: Pick<Turn, "items">): string {
  const blocks = turnBlocks(items);
  // 답이 없는 턴은 일하는 동안 쓴 글이라도 남긴다. 멈춘 턴의 빈 계획은 답이 아니다 (`answerText` 와 같다).
  const answered = blocks.some((block) => block.type === "agent" && !block.commentary && block.text.trim());
  const parts: string[] = [];
  let speaker = "";
  const say = (who: string, text: string) => {
    if (!text.trim()) return;
    if (who !== speaker) parts.push(`**${who}**`);
    speaker = who;
    parts.push(text.replace(/^\s*\n|\s+$/g, ""));
  };
  for (const block of blocks) {
    if (block.type === "user") say(t("conversation.copiedQuestion"), question(block));
    else if (block.type === "agent" && (!answered || !block.commentary)) say(t("conversation.copiedAnswer"), block.text);
    else if (block.type === "asked") say(t("conversation.copiedAnswer"), block.questions.map(({ question: asked, answer }) => `- ${asked}${answer === null ? "" : ` → ${answer}`}`).join("\n"));
  }
  return parts.join("\n\n");
}

export function conversationMarkdown(title: string | null, turns: readonly Pick<Turn, "items">[]): string {
  const said = turns.map(turnMarkdown).filter(Boolean).join("\n\n---\n\n");
  return `${title ? `# ${title}\n\n` : ""}${said}\n`;
}
