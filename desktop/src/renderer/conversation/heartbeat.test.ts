import { describe, expect, it } from "vitest";
import type { ThreadItem } from "../../shared/protocol/generated/v2/ThreadItem";
import { findTurns } from "./find";
import { questionsOf } from "./questionNav";
import type { TurnView } from "./transcript";
import { answerText, turnBlocks } from "./turnBlocks";

const request = (output: unknown, name = "automation_run") => ({ type: "functionCallOutput", id: "f", name, namespace: "agent", output }) as unknown as ThreadItem;
const answer = (text: string) => ({ type: "agentMessage", id: "a", text, phase: "final_answer" }) as unknown as ThreadItem;
const asked = request("<heartbeat>\n  <automation_id>check-1</automation_id>\n  <current_time_iso>2026-12-26T13:00:00Z</current_time_iso>\n  <instructions>\n배포를 확인하세요.\n끝났으면 알려 주세요.\n  </instructions>\n</heartbeat>\n");
const said = (message: string, before = "") => answer(`${before}<heartbeat>\n<automation_id>check-1</automation_id>\n<decision>NOTIFY</decision>\n<message>${message}</message>\n</heartbeat>\n`);

describe("a turn that a schedule started", () => {
  it("shows the request and the answer without the tags", () => {
    const items = [asked, said("**배포**가 끝났습니다.\n\n- 하나")];
    expect(turnBlocks(items)).toEqual([
      { type: "user", id: "f", text: "배포를 확인하세요.\n끝났으면 알려 주세요.", attachments: [{ label: "예약 작업이 보낸 글" }] },
      { type: "agent", id: "a", text: "**배포**가 끝났습니다.\n\n- 하나" },
    ]);
    expect(answerText(items)).toBe("**배포**가 끝났습니다.\n\n- 하나");
    expect(answerText([asked, said("짧은 말", "긴 보고\n")])).toBe("긴 보고\n\n짧은 말");
    const inside = "설정에 <instructions>keep</instructions> 를 넣으세요.";
    expect(turnBlocks([request(`<heartbeat><instructions>${inside}</instructions></heartbeat>`)])[0]).toMatchObject({ type: "user", text: inside });
  });

  it("is in the list of questions and in the search", () => {
    const turns = [{ id: "t", items: [asked, said("끝났습니다.")], startedAt: 5 }] as unknown as TurnView[];
    expect(questionsOf(turns)).toEqual([{ index: 0, text: "배포를 확인하세요.", askedAt: 5 }]);
    expect(["알려 주세요", "끝났습니다", "check-1"].map((words) => findTurns(turns, words).length)).toEqual([1, 1, 0]);
  });

  it("keeps other tool outputs and text about the tags", () => {
    for (const item of [request("<heartbeat></heartbeat>"), request("x"), request([{ type: "inputText", text: "x" }]), request("<heartbeat><instructions>x</instructions></heartbeat>", "lookup")]) {
      expect(turnBlocks([item])[0]?.type).toBe("activity");
    }
    const about = "이 모양입니다:\n```xml\n<heartbeat>\n<automation_id>a</automation_id>\n<decision>NOTIFY</decision>\n<message>m</message>\n</heartbeat>\n```";
    expect(answerText([asked, answer(about)])).toBe(about);
    const ordinary = [said("m", "이 모양입니다:\n")], text = (ordinary[0] as { text: string }).text;
    expect([answerText(ordinary), turnBlocks(ordinary)[0]]).toEqual([text, { type: "agent", id: "a", text }]);
    expect(findTurns([{ id: "t", items: ordinary }] as unknown as TurnView[], "check-1")).toEqual([0]);
  });
});
