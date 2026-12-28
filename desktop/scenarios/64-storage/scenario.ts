// plan 64 의 시안들이다: 저장 공간 패널에서 디스크를 채운 것을 찾고, 지우기 전에 볼 점을 확인한다.
// 열기: `npm run scenario -- 64-storage` · 찍기: `npm run scenario:capture -- 64-storage`
import type { Scenario, ScenarioStage } from "../../src/renderer/scenario/scenarioBridge";
import { answer, REPLY, WORKSPACE } from "./core";
import { StorageA } from "./variants/A";
import { StorageB } from "./variants/B";
import { StorageC } from "./variants/C";

const open = ["thread-entry", "tools-more", "storage-toggle"];
const stage = (name: string, text: readonly string[]): ScenarioStage =>
  ({ name, steps: open.map((click) => ({ click })), expect: { testIds: ["storage-look"], text: [REPLY, ...text] } });
/** 가장 큰 빌드 결과까지 가는 길이 시안마다 다르다. */
const folder = (...then: readonly string[]) => ({ folder: { steps: [...open, ...then].map((click) => ({ click })), expect: { testIds: ["storage-facts"], text: [REPLY, "Cargo 의 빌드 결과로 보입니다"] } } });

export const scenario: Scenario = {
  label: "plan 64 · 저장 공간",
  ui: { homeCwd: WORKSPACE },
  // 3시간 전에 분석한 PC, 가장 큰 빌드 결과를 골랐을 때, 한 번도 분석하지 않은 PC, 분석 중, 드라이브의 목록이 빈 PC (지금의 macOS) 이다.
  stages: [stage("done", ["남음"]), stage("folder", ["남음"]), stage("first", ["지우지 않습니다"]), stage("running", ["분석하고 있습니다."]), stage("nodrive", ["아직 분석할 수 없습니다."])],
  answer,
  variants: [
    { id: "A", label: "A · 비울 만한 것 먼저", slots: { "storage-panel": StorageA }, stages: folder("storage-open-target") },
    { id: "B", label: "B · 한 층씩 내려가기", slots: { "storage-panel": StorageB }, stages: folder("storage-open-minji", "storage-open-work", "storage-open-shop-api", "storage-open-target") },
    { id: "C", label: "C · 지도 먼저", slots: { "storage-panel": StorageC }, stages: folder("storage-open-work", "storage-open-target") },
  ],
};
