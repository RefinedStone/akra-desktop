import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, expect, it, vi } from "vitest";
import { setLanguage } from "../../shared/i18n";
import type { WatchCard } from "../../shared/akraWatch";
import type { WorkView } from "../../shared/akraWork";
import { WatchSheet, type useWatches } from "./WatchSheet";

const view: WorkView = { work: {
  id: "fixture", version: 1, project: "Project", projectId: {id: "project", generation: 1},
  repository: {id: "R_fixture", workspace: "/fixture", baseBranch: "dev"},
  goal: "Goal", check: null, revision: 1, stage: "done", decisions: [], chunks: [], questions: [], sheet: [],
  budget: {sendsLeft: 2, until: 0},
}, dotRoom: null };
const json: WatchCard = {workId: view.work.id, version: 1, status: "changed", path: "preferences.json",
  pointer: "/rememberModel", expected: true, observed: false, baseline: "a".repeat(40), commit: "b".repeat(40),
  checkedAt: 0, repairsLeft: 0, deadline: 0, ready: true};
const ci: WatchCard = {...json, kind: "ci", path: ".github/workflows/check.yml", expected: undefined, observed: undefined,
  ready: false, pointer: "", ci: {workflowId: "42", provider: "github-actions", baselineRun: "11", baselineAttempt: 2,
    currentRun: "12", currentAttempt: 1, readsLeft: 10, until: 0}};

const copy = {
  ko: {register: "완료 커밋의 JSON 값을 새 감시 기준으로 등록합니다", jsonBase: "등록한 설정 기준",
    jsonSource: "완료 커밋에서 읽어 새로 등록한 값입니다.", jsonNote: "완료 당시 이 설정의 동작을 시험했다는 근거는 아닙니다.", changed: "등록한 기준과 설정이 달라졌습니다",
    merged: "병합됨 · 등록한 설정 확인 중", ciBase: "완료 커밋 CI 통과", ciRun: "실행 #11, 시도 2"},
  en: {register: "Register a JSON value from the completed commit as a new watch criterion", jsonBase: "Registered setting baseline",
    jsonSource: "This value was read from the completed commit and newly registered.", jsonNote: "This does not show that the setting's behavior was tested when the work was completed.", changed: "The setting differs from its registered baseline",
    merged: "Merged · checking the registered setting", ciBase: "CI pass on completed commit", ciRun: "Run #11, attempt 2"},
} as const;

afterEach(() => setLanguage("ko"));

it.each(["ko", "en"] as const)("distinguishes a newly registered setting from a historical CI pass in %s", language => {
  setLanguage(language);
  const expected = copy[language];
  const run = vi.fn(async () => {});
  const render = (card?: WatchCard, loaded = true) => {
    const state: ReturnType<typeof useWatches> = {run, select: vi.fn(), chosen: view, card, choices: [view], decisions: [],
      alerts: [], cards: card ? [card] : [], loaded, registrationDraft: loaded && !card, problem: false, busy: false, supported: true};
    return renderToStaticMarkup(createElement(WatchSheet, {view, state, back: vi.fn()}));
  };
  const registration = render();
  expect(registration).toContain(expected.register);
  expect(registration).not.toContain(expected.ciBase);
  const setting = render(json);
  expect(setting).toContain(expected.jsonBase);
  expect(setting).toContain(expected.jsonSource);
  expect(setting).toContain(expected.changed);
  // React escapes the apostrophe in text; test the visible string, not the HTML encoding.
  expect(setting.replaceAll("&#x27;", "'")).toContain(expected.jsonNote);
  expect(setting).not.toContain(expected.ciBase);
  expect(render({...json, status: "merged"})).toContain(expected.merged);
  const workflow = render(ci);
  expect(workflow).toContain(expected.ciBase);
  expect(workflow).toContain(expected.ciRun);
  expect(workflow).not.toContain(expected.jsonBase);
  expect(workflow).not.toContain(expected.jsonSource);
  expect(workflow.replaceAll("&#x27;", "'")).not.toContain(expected.jsonNote);
  // A reloading or locked-out scope must not expose even the old baseline detail.
  const loading = render(json, false);
  expect(loading).not.toContain("preferences.json");
  expect(loading).not.toContain(expected.jsonBase);
  expect(run).not.toHaveBeenCalled();
});
