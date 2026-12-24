// plan 53 의 시나리오 값이 제품이 읽는 모양인지 본다. 모양이 다르면 단추가 움직이지 않는다.
import { expect, it } from "vitest";

import { answer, demandsAt, REPOS } from "../scenarios/53-fleet-board/core";
import { attentionFailureTurn } from "../src/renderer/conversation/attentionFailure";
import { prCreationOfferTarget } from "../src/renderer/kernel/kernelConnection";

const only = (cause: string) => demandsAt("busy").filter((each) => each.item.cause === cause);

it("PR 등록 제안과 실패한 턴을 제품의 파서가 읽는다", () => {
  expect(only("pr_creation_offered").map((each) => prCreationOfferTarget(each.item))).toEqual([{ repository: "example/shop-web", number: 218, revision: 1 }]);
  expect(only("turn_failed").map((each) => attentionFailureTurn(each.item))).toEqual(["turn_index"]);
});

it("커널의 답은 화면의 할 일과 같다", () => {
  const read = REPOS.flatMap((workspace) => (answer("akra/kernel/fleet_attention", { workspace }, "busy") as { result: { items: { id: string }[] } }).result.items);
  expect(read.map((item) => item.id).sort()).toEqual(demandsAt("busy").map((each) => each.item.id).sort());
  const silent = () => answer("akra/kernel/fleet_attention", { workspace: REPOS[1] }, "partial");
  expect(silent()).toHaveProperty("error");
  // "연결" 을 누르면 커널이 답한다. 다른 저장소의 항목을 여는 데에는 두 답의 커널 이름이 같아야 한다.
  expect(answer("akra/kernel/attach", { workspace: REPOS[1] }, "partial")).toMatchObject({ result: { kernel: `kernel-${REPOS[1]}` } });
  expect(silent()).toMatchObject({ result: { kernel: `kernel-${REPOS[1]}` } });
});
