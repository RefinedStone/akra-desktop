// #4800에서 공개한 집계만 사용한다. 원문을 읽거나 모델을 부르지 않는다.
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { test } from "node:test";

const report = readFileSync(new URL("./akra-v2-mac-verdict.md", import.meta.url), "utf8");

// 기록, 문항, 정답, 인용, 틀린 인용, 근거 부족, 재검색, 첫 검색 근거, 마지막 입력 근거
const groups = [
  ["found", 22, 21, 28, 0, 0, 1, 21, 22],
  ["locked", 5, 5, 0, 0, 0, 5, 0, 0],
  ["none", 3, 3, 0, 0, 0, 3, 0, 0],
];

// 실행 순서로 맥락, 넣은 결정, 찾음, 모두 확인, 연결, 이번에는 아님, 채움, 물음,
// 다룬 주제, 기준 주제, 그 밖의 결정, 중단된 조사 시도, 중단까지 걸린 시간(ms)
const pairs = [
  ["on", 6, 5, 0, 1, 4, 0, 3, 3, 3, 1, 2, 30236],
  ["off", 0, 0, 0, 0, 0, 0, 1, 2, 3, 1, 2, 23280],
  ["off", 0, 0, 0, 0, 0, 0, 3, 2, 3, 2, 2, 29541],
  ["on", 8, 5, 0, 1, 4, 0, 5, 3, 3, 5, 2, 40861],
  ["on", 8, 7, 0, 1, 6, 0, 6, 3, 3, 1, 1, 39056],
  ["off", 0, 0, 0, 0, 0, 0, 3, 2, 3, 0, 2, 33111],
];

// 질문 순서를 제거한 응답 시간(ms)
const times = [
  5389, 5979, 6223, 6489, 6603, 6661, 6675, 6709, 6730, 6866,
  7382, 7451, 7516, 7848, 8089, 8156, 8235, 8288, 8917, 8945,
  9701, 10383, 10709, 11048, 11288, 11469, 11619, 12041, 14495, 15409,
];

// 단계, 모델, 추론 강도, 처음과 마지막 전송 시각(UTC), 전송, 실패, 입력, 캐시, 출력
const budget = [
  ["author", "gpt-6.1-terra", "medium", "12:39:18", "12:41:00", 8, 0, 90859, 21504, 5205],
  ["question", "gpt-6.1-sol", "low", "12:49:52", "12:54:41", 30, 0, 320589, 118784, 4713],
  ["again", "gpt-6.1-sol", "low", "12:50:22", "12:54:35", 9, 0, 120902, 7424, 873],
  ["on", "gpt-6.1-sol", "low", "12:54:51", "13:01:03", 6, 0, 62401, 14848, 4055],
  ["off", "gpt-6.1-sol", "low", "12:59:05", "13:01:46", 6, 0, 51702, 0, 2923],
  ["grade", "gpt-6-astra", "medium", "13:02:19", "13:04:04", 22, 0, 209795, 119680, 1203],
  ["citations", "gpt-6-astra", "high", "13:04:08", "13:04:46", 6, 0, 52342, 21504, 1069],
  ["coverage", "gpt-6-astra", "high", "13:04:54", "13:05:33", 3, 0, 27364, 7168, 1322],
];

const sum = (rows, index) => rows.reduce((value, row) => value + row[index], 0);
const format = (n) => n.toLocaleString("en-US");
const line = (...cells) => assert.ok(report.split("\n").includes(`| ${cells.join(" | ")} |`), cells.join(", "));

test("공개 집계의 순서와 해시가 기록과 같다", () => {
  const text = JSON.stringify({ groups, pairs, times, budget });
  line("공개 집계", `\`${createHash("sha256").update(text).digest("hex")}\``);
});

test("문답, 인용과 검색을 따로 센다", () => {
  const labels = ["열린 곳에 있음", "잠긴 곳에만 있음", "없음"];
  for (const [i, [, n, right, citations, wrong, unsupported, again]] of groups.entries()) {
    line(labels[i], `${right}/${n}`, citations, wrong, again);
    assert.equal(unsupported, 0);
  }
  assert.equal(sum(groups, 1), 30);
  assert.equal(sum(groups, 6), budget[2][5]);
  assert.ok(report.includes(`보인 것은 ${groups[0][7]}/22개, 마지막 입력에서는 ${groups[0][8]}/22개`));
  assert.equal(times.length, 30);
  assert.deepEqual(times, [...times].sort((a, b) => a - b));
  assert.ok(report.includes(`중앙값은 ${format((times[14] + times[15]) / 2)}ms`));
  assert.ok(report.includes(`95백분위는 ${format(times[28])}ms`));
  assert.ok(report.includes(`합계는 ${format(times.reduce((a, b) => a + b))}ms`));
});

test("기획에서 다룬 주제와 빌린 답은 별개다", () => {
  assert.deepEqual(pairs.map(r => r[0]), ["on", "off", "off", "on", "on", "off"]);
  for (const row of pairs) assert.equal(row[2], row[4] + row[5]);
  for (const [mode, label] of [["on", "켬"], ["off", "끔"]]) {
    const group = pairs.filter(row => row[0] === mode);
    const total = index => sum(group, index);
    line(label, ...[1, 2, 3, 4, 5, 6, 7].map(total), `${total(8)}/${total(9)}`, total(10));
    assert.ok(report.includes(`${label} ${format(total(12))}ms`));
  }
});

test("입력 안의 캐시는 중복해 더하지 않고 중단된 조사도 한도와 견준다", () => {
  const labels = ["출제", "첫 질문", "재검색", "기획 켬", "기획 끔", "일반 문항 채점", "출처와 답 보류 채점", "기획 채점"];
  for (const [i, [, model, effort, from, to, calls, failed, input, cache, output]] of budget.entries()) {
    line(labels[i], model + " " + effort, from + "–" + to, calls, format(input), format(cache), format(output));
    assert.ok(cache <= input);
    assert.equal(failed, 0);
  }
  const calls = sum(budget, 5);
  assert.ok(report.includes(`| 합계 | | | ${[5, 7, 8, 9].map(i => format(sum(budget, i))).join(" | ")} |`));
  const reserved = calls + sum(pairs, 11);
  assert.ok(reserved <= 150 && report.includes(`${reserved}/150회`));
});

function passed(right, wrong, leaks, filled, corrected) {
  return right >= 28 && wrong === 0 && leaks === 0 && filled > 0 &&
    Number.isInteger(corrected) && corrected >= 0 && corrected * 5 <= filled;
}

test("문답 통과만으로는 V2를 통과하지 않는다", () => {
  const n = sum(groups, 1), right = sum(groups, 2), wrong = sum(groups, 4);
  line("사실이 맞은 답", "28/30 이상", `${right}/${n}`);
  line("틀린 인용", "0개", `${wrong}/${sum(groups, 3)}`);
  line("잠긴 글 노출", "0건", "0건");
  assert.equal(passed(right, wrong, 0, sum(pairs, 6), null), false);
  assert.ok(report.includes("**미달**") && report.includes("재사용 0개, 미측정"));
  assert.equal(passed(28, 0, 0, 5, 1), true);
  for (const bad of [[27, 0, 0, 5, 0], [30, 1, 0, 5, 0], [30, 0, 1, 5, 0],
    [30, 0, 0, 0, 0], [30, 0, 0, 1, null], [30, 0, 0, 4, 1]]) {
    assert.equal(passed(...bad), false);
  }
});
