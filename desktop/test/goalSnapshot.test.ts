import { readFileSync } from "node:fs";
import { expect, it } from "vitest";
import { blockingGoal, budgetLabel, canConfirmVerification, criterionLabel, goalStatus, toolReceiptLabel } from "../src/renderer/session/goalControl";
import { displayGoals, parseGoalSnapshot } from "../src/renderer/session/goalSnapshot";

const contract = JSON.parse(readFileSync(new URL("../../tests/fixtures/goal_contract_v1.json", import.meta.url), "utf8"));
const snapshot = contract.snapshot;
const sample = snapshot.goals[0];
const view = (extra: object) => displayGoals(parseGoalSnapshot({ goals: [{ ...sample, ...extra }] }))[0]!;

it("uses the Rust list golden without flattening project state or replay into approval", () => {
  const wire = parseGoalSnapshot({ ...snapshot, replayed: true, privateDiagnostic: "internal" });
  expect(wire.projects).toEqual(snapshot.projects);
  expect(wire.replayed).toBe(true);
  expect(wire.goals[0]?.project?.id).toBe("sample");
  expect(wire).not.toHaveProperty("privateDiagnostic");
  const goals = displayGoals(wire);
  expect(goals.map(goal => goal.id)).toEqual(["other-A", "other-B"]);
  expect(goals[0]).not.toHaveProperty("project");
  expect(goals[0]).not.toHaveProperty("capacity");
  expect(goals[0]?.approved).toBe(false);
  expect(goals[0]?.tasks).toEqual(sample.tasks);
  expect(parseGoalSnapshot({ goals: [] })).toStrictEqual({ goals: [] });
  expect(parseGoalSnapshot({ goals: [], projects: null, replayed: null }))
    .toStrictEqual({ goals: [], projects: null, replayed: null });
  expect(parseGoalSnapshot({ goals: [], replayed: false }).replayed).toBe(false);
});

it("shows the approved budget only when the host sends both limits", () => {
  const until = Date.UTC(2026, 11, 26);
  expect(budgetLabel(view({}))).toBeNull();
  expect(budgetLabel(view({ remaining: { ...sample.remaining, requests: 4 } }))).toBeNull();
  expect(budgetLabel(view({ remaining: { ...sample.remaining, requests: 0, until } })))
    .toBe(`승인한 예산 · 새 요청 0회 남음 · ${new Date(until).toLocaleString("ko-KR")}까지`);
  expect(() => view({ remaining: { ...sample.remaining, requests: -1, until } })).toThrow();
});

it("names the allowed paths and leaves every other criterion as written", () => {
  expect(criterionLabel("changes-only:src/a, docs")).toBe("이 경로만 변경 · src/a, docs");
  expect(criterionLabel("changes-only:")).toBe("changes-only:");
  expect(criterionLabel("화면을 직접 확인한다")).toBe("화면을 직접 확인한다");
});

it("accepts legacy drafts, zero host revisions and absent controls, not journal-only fields", () => {
  const draft = view({
    capacity: { token: "synthetic", revision: 0, reason: "stale", used: null, own: true },
    pull: null, hasActive: undefined, turnBlock: null, previousRooms: ["old"], guidance: "internal",
    scope: "internal", tasks: [{ id: "T1", title: "", dependsOn: [], acceptanceCriteria: [] }],
    continuations: [{ taskId: "T1", remaining: "internal", sequence: 42, verification: { result: "noProgress" } }],
  });
  expect(draft.capacity).toStrictEqual({ token: "synthetic", revision: 0, reason: "stale", used: null });
  expect(draft.previousRooms).toEqual(["old"]);
  expect(draft.continuations).toEqual([{ taskId: "T1", verification: { result: "noProgress" } }]);
  expect(draft.tasks[0]?.title).toBe("");
  expect(JSON.stringify(draft)).not.toContain("internal");
  expect(blockingGoal([draft], draft.threadId)).toBeUndefined();
});

it("keeps merge history separate from review evidence and preserves user-only confirmation", () => {
  const pull = {
    taskId: "T1", nextCheckAt: 8,
    link: { repository: "example/app", number: 17, base: "dev", head: "a".repeat(40), mergeIndex: 0, reviewIndex: 1 },
    receipt: { mergeCommit: "b".repeat(40), mergedAt: 5, mergedBy: "person", observedAt: 6, reviewer: null },
  };
  const verify = (source: string) => view({
    phase: "verify", sequence: 1, planVersion: 2, pullHistory: [pull],
    verification: { taskId: "T1", planVersion: 2, attempt: 1, status: "unavailable", criteria: [{ index: 0, source, status: "unavailable" }] },
  });
  expect(verify("githubCheck").pullHistory).toEqual([pull]);
  expect(canConfirmVerification(verify("githubCheck"))).toBe(false);
  expect(canConfirmVerification(verify("userReview"))).toBe(true);
});

it("does not turn uncertain delivery, a reconnect or a stopped phase into completion", () => {
  const restored = parseGoalSnapshot(contract.deliveryUnknownSnapshot);
  expect(restored.projects).toEqual(snapshot.projects);
  const goals = displayGoals(restored);
  const unknown = goals[0]!;
  expect(blockingGoal(goals, "other")).toBe(unknown);
  expect(unknown.recovery).toStrictEqual({
    state: "deliveryUnknown", nextAction: "observe", pageObservedAt: null, markerObservedAt: null,
    tunnelObservedAt: null, nextCheckAt: 1500, canStop: false,
  });
  expect(unknown.continuations).toStrictEqual([{ taskId: "T1", verification: null }]);
  expect(unknown.turnBlock).toStrictEqual({
    goalId: unknown.id, reason: "deliveryUnknown", global: true, canCheck: true, canRetryNotSent: false,
  });
  expect(unknown.canRetryNotSent).toBe(false);
  expect(goalStatus(view({ phase: "stopped" }))).toBe("중단됨");
  expect(view({ phase: "uncertain", events: [{ at: 4, kind: "reconnected", message: "연결 복구" }] }).phase).toBe("uncertain");
});

it("projects only known receipt limits onto the visible observation label", () => {
  const receipt = (limit?: unknown) => view({ toolReceipt: { state: "localAdvisory", limit } }).toolReceipt!;
  const normal = toolReceiptLabel(receipt());
  expect(receipt("legacyReader").limit).toBe("legacyReader");
  expect(toolReceiptLabel(receipt("legacyReader"))).toBe(normal + " · 읽기 버전 미확인 · 256 KiB 제한");
  expect(receipt("unknownWriter").limit).toBe("unknownWriter");
  expect(toolReceiptLabel(receipt("unknownWriter"))).toBe(normal + " · 호스트 관측 한도 미확인");
  for (const unknown of ["future-limit", "constructor", { private: "internal" }, null]) {
    expect(receipt(unknown)).not.toHaveProperty("limit");
    expect(toolReceiptLabel(receipt(unknown))).toBe(normal);
  }
});

it("rejects malformed or unfamiliar state as one bad snapshot without copying private details", () => {
  for (const input of [
    null, {}, { goals: {} }, { goals: [null] }, { goals: [sample, sample] },
    { goals: [], replayed: "false" }, { goals: [], projects: [{ complete: true }] },
    ...[
      { id: "" }, { threadId: null }, { revision: "1" }, { index: -1 }, { revision: 2 ** 54 },
      { tasks: [null] }, { tasks: [sample.tasks[0], sample.tasks[0]] }, { events: [{}] }, { auto: "true" },
      { phase: "private-future-phase" }, { phase: "constructor" }, { capacity: { reason: "unknown" } },
      { recovery: { state: "future", nextAction: "observe", canStop: false } },
      { recovery: { state: "observing", nextAction: "future", canStop: false } },
      { verification: { status: "unknown", taskId: "T1", attempt: 1, criteria: [] } },
      { turnBlock: { goalId: "different", reason: "queued", global: true, canCheck: true, canRetryNotSent: false } },
      { pullHistory: [{ link: null }] }, { available: null }, { toolReceipt: { state: "new" } },
    ].map(patch => ({ goals: [{ ...sample, ...patch }] })),
  ]) expect(() => parseGoalSnapshot(input)).toThrow(/^목표 상태를 읽을 수 없습니다\.$/);
});

it("decodes the Rust user-confirmation projection without exposing the journal evidence", () => {
  const contract = JSON.parse(readFileSync(new URL("../../tests/fixtures/goal_unavailable_confirmation_v1.json", import.meta.url), "utf8"));
  const shown = view({ ...contract, verifiedSteps: [{ secret: "not exposed" }] });
  expect(shown.userConfirmedFiles).toEqual(contract.userConfirmedFiles);
  expect(shown).not.toHaveProperty("verifiedSteps");
  expect(view({}).userConfirmedFiles).toBeUndefined();
  for (const bad of [{ taskId: "", confirmedAt: 41, criteria: [] }, { taskId: "T1", confirmedAt: "41", criteria: [] },
    { taskId: "T1", confirmedAt: 41, criteria: [5] }]) expect(() => view({ userConfirmedFiles: [bad] })).toThrow();
});
