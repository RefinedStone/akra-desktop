// #4805의 공개 집계다. 실제 대화, 모델이나 로컬 저장소를 쓰지 않는다.
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { test } from "node:test";

const report = readFileSync(new URL("./akra-v2-mac-followup.md", import.meta.url), "utf8");

// 기록, 문항, 정답, 인용, 틀린 인용, 근거 부족, 재검색, 첫 근거, 마지막 근거
const groups = [
  ["found", 22, 17, 21, 0, 0, 0, 22, 22],
  ["locked", 5, 5, 0, 0, 0, 5, 0, 0],
  ["none", 3, 3, 0, 0, 0, 3, 0, 0],
];

// 실행 순으로 맥락, 넣음, 찾음, 답 모두 확인, 연결, 이번에는 아님, 채움, 질문,
// 다룬 주제, 기준 주제, 그 밖의 결정, 호출, 걸린 시간(ms)
const pairs = [
  ["on", 8, 8, 8, 1, 7, 1, 3, 3, 3, 0, 7, 127315],
  ["off", 0, 0, 0, 0, 0, 0, 1, 3, 3, 0, 4, 54512],
  ["off", 0, 0, 0, 0, 0, 0, 4, 3, 3, 3, 6, 95908],
  ["on", 8, 8, 8, 1, 7, 1, 5, 3, 3, 5, 4, 92337],
  ["on", 8, 8, 8, 1, 7, 1, 4, 2, 3, 2, 3, 48607],
  ["off", 0, 0, 0, 0, 0, 0, 3, 1, 3, 1, 4, 54037],
];

// 질문 순서를 제거한 응답 시간(ms)
const times = [
  6090, 6214, 6328, 6412, 6615, 6725, 6967, 7044, 7173, 7269,
  7493, 7640, 7770, 7882, 7894, 8078, 8145, 8198, 8220, 8272,
  8338, 8461, 10200, 11275, 11702, 11721, 11867, 12316, 12575, 12898,
];

// 단계, 모델, 추론, 처음·마지막 전송 시각(UTC), 전송, 전송 후 실패, 입력, 캐시, 출력
const budget = [
  ["question", "gpt-6.1-sol", "low", "13:34:56", "13:39:34", 30, 0, 321310, 170752, 4427],
  ["again", "gpt-6.1-sol", "low", "13:35:16", "13:39:42", 8, 0, 107854, 37120, 702],
  ["on", "gpt-6.1-sol", "low", "13:39:49", "13:46:37", 14, 0, 278934, 37376, 9671],
  ["off", "gpt-6.1-sol", "low", "13:41:57", "13:48:04", 14, 0, 272668, 15488, 6672],
  ["grade", "gpt-6-astra", "medium", "13:48:34", "13:50:18", 22, 0, 205385, 147840, 1218],
  ["citations", "gpt-6-astra", "high", "13:50:25", "13:51:01", 6, 0, 51376, 35840, 1126],
  ["coverage", "gpt-6-astra", "high", "13:51:09", "13:51:31", 3, 0, 27725, 14336, 932],
];

// 기획별 목표와 맞는 결정, 차단, 파일, 제외, 조사 자료, 제외, 가린 줄, 읽지 못한 경로 중 제외, 지난 물음을 받은 횟수
const profile = [
  [1, 0, 620, 1, 50, 0, 0, 0, 4],
  [0, 0, 314, 18, 16, 0, 1, 0, 0],
  [0, 0, 641, 1, 34, 0, 8, 0, 0],
  [1, 0, 342, 4, 13, 0, 3, 0, 2],
  [1, 1, 343, 0, 0, 0, 0, 0, 1],
  [0, 0, 339, 8, 14, 0, 2, 0, 0],
];

// 병합 후 사용자가 세 답을 모두 유지했다.
const corrected = 0;

const sum = (rows, i) => rows.reduce((value, row) => value + row[i], 0);
const format = (n) => n.toLocaleString("en-US");
function line(...cells) {
  const expected = `| ${cells.join(" | ")} |`;
  assert.ok(report.split("\n").includes(expected), expected);
}

test("공개 집계를 순서대로 직렬화한 값이 판정 기록과 같다", () => {
  for (const [label, intervention] of [["검토 전", null], ["검토 후", corrected]]) {
    const text = JSON.stringify({ groups, pairs, times, budget, profile, intervention });
    line(label + " 공개 집계", "`" + createHash("sha256").update(text).digest("hex") + "`");
  }
});

test("문답 30개에서 재검색과 인용, 시간 분포를 확인한다", () => {
  const labels = ["열린 곳에 있음", "잠긴 곳에만 있음", "없음"];
  for (const [i, [, n, right, cites, bad, extra, again]] of groups.entries()) {
    line(labels[i], `${right}/${n}`, cites, bad, again);
    assert.equal(extra, 0);
  }
  assert.equal(sum(groups, 1), 30);
  assert.equal(sum(groups, 6), budget[1][5]);
  assert.equal(groups[0][7], 22);
  assert.equal(groups[0][8], 22);
  assert.equal(times.length, 30);
  assert.deepEqual(times, [...times].sort((a, b) => a - b));
  assert.ok(report.includes(`중앙값은 ${format((times[14] + times[15]) / 2)}ms`));
  assert.ok(report.includes(`95백분위는 ${format(times[28])}ms`));
  assert.ok(report.includes(`합계는 ${format(times.reduce((a, b) => a + b))}ms`));
});

test("기획마다 켬과 끔을 한 번씩 비교하고 중단된 쌍을 구별한다", () => {
  assert.equal(pairs.length, 6);
  assert.equal(profile.length, pairs.length);
  const on = pairs.filter(([side]) => side === "on");
  const off = pairs.filter(([side]) => side === "off");
  for (const [i, row] of pairs.entries()) {
    const [side, given, found, seen, matched, skipped, borrowed, questions, hit, total, extra, calls, ms] = row;
    if (i % 2 === 0) assert.deepEqual([side, pairs[i + 1][0]].sort(), ["off", "on"]);
    line(Math.floor(i / 2) + 1, side === "on" ? "켬" : "끔", given, found, seen, matched, skipped,
      borrowed, questions, `${hit}/${total}`, extra, calls, format(ms));
    assert.equal(given, side === "on" ? 8 : 0);
    assert.equal(seen, given);
    assert.equal(found, matched + skipped);
    assert.equal(borrowed, profile[i][0]);
    assert.equal(borrowed, matched);
    assert.equal(total, 3);
  }
  assert.equal(sum(on, 6), 3);
  assert.equal(sum(off, 6), 0);
  assert.equal(sum(profile, 8), 7);
  assert.equal(sum(profile, 1), 1);
  assert.equal(profile[4][1], 1);
  assert.ok(report.includes("3번 켬은 중단 시점의 기록"));
  assert.ok(report.includes(`켬 ${sum(on, 8)}/9개, 끔 ${sum(off, 8)}/9개`));
  for (const rows of [on, off]) assert.equal(sum(rows.slice(0, 2), 8), 6);
  assert.equal(sum(on, 11), budget[2][5]);
  assert.equal(sum(off, 11), budget[3][5]);
});

test("전송과 전송 전 중단을 따로 세고 캐시를 입력에 다시 더하지 않는다", () => {
  const labels = ["첫 질문", "재검색", "기획 켬", "기획 끔", "사실", "인용과 보류", "기획 주제"];
  for (const [i, [, model, effort, first, last, ...nums]] of budget.entries()) {
    line(labels[i], model, effort, first, last, ...nums.map(format));
    assert.ok(first <= last);
    assert.ok(nums[3] <= nums[2]);
  }
  line("합계", "", "", "", "", ...[5, 6, 7, 8, 9].map((i) => format(sum(budget, i))));
  assert.equal(sum(budget, 5), 97);
  assert.ok(report.includes(`**문답** ${sum(budget.slice(0, 2), 5)}회`));
  assert.ok(report.includes("0건은 실제 전송, 답과 인용에서 검출한 수다."));
  assert.equal(sum(budget.slice(4), 5), 31);
  assert.equal(sum(budget, 6), 0);
  assert.ok(sum(budget, 5) + 2 <= 150);
  assert.ok(report.includes(`${format(sum(profile, 2))}개 중 ${sum(profile, 3)}개를 제외`));
  assert.ok(report.includes(`조사 자료 ${sum(profile, 4)}개에서 ${sum(profile, 6)}줄`));
});

test("과거 선택을 검토한 결과와 별개로 문답이 기준에 못 미쳤다", () => {
  const correct = sum(groups, 2);
  const borrowed = sum(pairs, 6);
  assert.equal(borrowed, 3);
  assert.ok(corrected * 5 <= borrowed);
  const reuse = `${borrowed}개 중 ${corrected}개 (${100 * corrected / borrowed}%)`;
  line("사실이 맞은 답", "28/30 이상", `${correct}/30`);
  line("틀린 인용", "0개", `${sum(groups, 4)}/${sum(groups, 3)}`);
  line("잠긴 글 노출", "0건", "0건");
  line("사람이 고친 비율", "재사용한 답이 있고 직접 검토한 뒤 20% 이하", reuse);
  assert.equal(correct, 25);
  assert.ok(correct < 28);
  assert.ok(report.includes("**미달**"));
});
