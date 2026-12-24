// plan 52 의 시나리오에서 확장, 위임, 앱 설정의 켜기·끄기가 실제로 상태를 바꾸는지 본다.
import { expect, it } from "vitest";

import { answer, bridge } from "../scenarios/52-settings/core";
import { BASE_SCENARIO } from "../src/renderer/scenario/baseScenario";
import { createScenarioBridge } from "../src/renderer/scenario/scenarioBridge";

const open = () => createScenarioBridge({ label: "시험", stages: [{ name: "open", expect: { testIds: ["settings"] } }], answer, bridge }, BASE_SCENARIO, null);
const list = (kernel: string) => (answer("akra/kernel/extensions/list", { kernel }) as { result: { id: string; enabled: boolean; lifecycle: string; revision: number }[] }).result;
const configure = (extension: string, enabled: boolean, expected_revision: number) =>
  answer("akra/kernel/extensions/call", { extension, action: "configure", input: { enabled, expected_revision } });

it.each([["scenario-kernel", "akra.tech-blog"], ["scenario-extensions", "akra.storage-analysis"]])("%s 의 확장을 켜고 끄면 다음 목록이 바뀐다", (kernel, id) => {
  const before = list(kernel);
  expect(before.map((item) => item.id)).toEqual([id]);
  const { enabled, revision } = before[0]!;
  expect(configure(id, !enabled, revision)).toHaveProperty("result");
  expect(list(kernel)[0]).toMatchObject({ enabled: !enabled, lifecycle: enabled ? "disabled" : "enabled", revision: revision + 1 });
  expect(configure(id, enabled, revision)).toHaveProperty("error");
  expect(configure(id, enabled, revision + 1)).toHaveProperty("result");
  expect(list(kernel)[0]).toMatchObject({ enabled });
});

it("위임과 앱 설정은 바꾼 값을 다시 읽는다", async () => {
  const { bridge: akra, missing } = open();
  expect(await akra.delegatedChat.setEnabled(true)).toMatchObject({ enabled: true, active: true, reason: null });
  expect(await akra.delegatedChat.state()).toMatchObject({ enabled: true, revision: 1 });
  expect(await akra.delegatedChat.setEnabled(false)).toMatchObject({ enabled: false, reason: "disabled", revision: 2 });
  await akra.settings.set({ notifications: { sound: false } });
  expect((await akra.settings.get()).notifications.sound).toBe(false);
  expect(missing).toEqual([]);
});
