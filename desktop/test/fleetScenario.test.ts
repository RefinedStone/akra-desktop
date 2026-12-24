// plan 53 의 시나리오 값이 제품이 읽는 모양인지 본다. 모양이 다르면 시안에서 되는 일이 제품에서는 안 된다.
import { expect, it } from "vitest";

import { answer, demandsAt, REPOS, WORKSPACE } from "../scenarios/53-fleet-board/core";
import { attentionFailureTurn } from "../src/renderer/conversation/attentionFailure";
import { prCreationOfferTarget } from "../src/renderer/kernel/kernelConnection";

const only = (cause: string) => demandsAt("busy").filter((each) => each.item.cause === cause);

it("PR 등록 제안과 실패한 턴을 제품의 파서가 읽는다", () => {
  expect(only("pr_creation_offered").map((each) => prCreationOfferTarget(each.item))).toEqual([{ repository: "example/shop-web", number: 218, revision: 1 }]);
  expect(only("turn_failed").map((each) => attentionFailureTurn(each.item))).toEqual(["turn_index"]);
});

it("실패 기록과 PR 등록은 연결된 저장소의 일이다", () => {
  // 제품은 다른 저장소의 실패 기록을 읽지 않고, 다른 저장소의 PR 을 등록하지 않는다.
  const attached = demandsAt("busy").filter((each) => each.failure || each.item.cause === "pr_creation_offered");
  expect(attached.length).toBeGreaterThan(0);
  expect(attached.every((each) => each.repo === WORKSPACE)).toBe(true);
});

it("커널의 답은 화면의 할 일과 같다", () => {
  const read = REPOS.flatMap((workspace) => (answer("akra/kernel/fleet_attention", { workspace }, "busy") as { result: { items: { id: string }[] } }).result.items);
  expect(read.map((item) => item.id).sort()).toEqual(demandsAt("busy").map((each) => each.item.id).sort());
  expect(answer("akra/kernel/fleet_attention", { workspace: REPOS[1] }, "partial")).toHaveProperty("error");
});
