import { describe, expect, it } from "vitest";

import { shownUserText } from "./agentAnswer";
import { parseQuestionReply, questionReplyMessage } from "./questionReply";

const reply = { itemId: "call_1", index: 0, question: "어느 색으로 할까요?", answer: "파랑 \"진한\"" };

describe("question replies", () => {
  it("writes the text that the Codex clients write, and reads it back", () => {
    const text = questionReplyMessage([reply]);
    expect(text).toBe('<send_user_message_question_reply>\n[{"questionItemId":"[\\"request_user_input_async\\",\\"call_1\\",0]","question":"어느 색으로 할까요?","answer":"파랑 \\"진한\\""}]\n</send_user_message_question_reply>');
    expect(parseQuestionReply(text)).toEqual([reply]);
    expect(shownUserText(questionReplyMessage([reply, { ...reply, index: 1, question: "**크기**는?\n- 버튼 기준", answer: "크게" }])))
      .toBe('파랑 "진한"\n질문: 어느 색으로 할까요?\n\n크게\n질문: 크기는?');
  });

  it("leaves a text that is not a reply alone", () => {
    for (const text of ["안녕하세요", "<send_user_message_question_reply>\n[]\n</send_user_message_question_reply>",
      "<send_user_message_question_reply>\n{broken\n</send_user_message_question_reply>",
      '<send_user_message_question_reply>\n[{"questionItemId":"other","question":"q","answer":"a"}]\n</send_user_message_question_reply>']) {
      expect(parseQuestionReply(text)).toBeNull();
      expect(shownUserText(text)).toBe(text);
    }
  });
});
