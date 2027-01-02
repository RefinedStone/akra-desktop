import { expect, it } from "vitest";

import { conversationTerminals, forgetEnded } from "./conversationTerminals";

it("forgets a terminal only when a read says that its conversation ended", () => {
  const terminal = { show: () => undefined, take: () => true };
  conversationTerminals.set("a", terminal).set("b", terminal).set("starting", terminal);
  forgetEnded({ a: "open", b: "open" });
  forgetEnded(null);
  expect([...conversationTerminals.keys()]).toEqual(["a", "b", "starting"]);
  // 읽지 못한 동안 끝났다. 막 시작한 것은 아직 목록에 나온 적이 없다.
  forgetEnded({ a: "running" });
  expect([...conversationTerminals.keys()]).toEqual(["a", "starting"]);
});
