// #4649의 공개 집계만 읽는다. 외부 계정, 모델, 작업 장부는 사용하지 않는다.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

const report = readFileSync(new URL("./akra-v3-verdict.md", import.meta.url), "utf8");

function table(header) {
  const start = report.split(`| ${header} |`);
  assert.equal(start.length, 2, header);
  const [, rule, ...lines] = start[1].split("\n\n", 1)[0].split("\n");
  assert.match(rule, /^\| ---/);
  return lines.map(line => line.slice(1, -1).split("|").map(cell => cell.trim()));
}

function time(value) {
  const result = Date.parse(`2027-01-02T${value}Z`);
  assert.ok(Number.isFinite(result), value);
  return result;
}

const sum = values => values.reduce((a, b) => a + b, 0);
const events = new Map(table("사건").map(([name, at]) => [name, time(at)]));
const start = events.get("첫 말");
const assigned = events.get("세 일 배정");
const opened = events.get("A 질문 열림");
const answer = events.get("A 첫 답 저장");
const delay = events.get("B·C 확인 뒤 위임한 선택 시작") - opened;

test("두 일의 검증과 장부 완료가 모두 첫 답보다 앞선다", () => {
  const order = [...events.values()];
  assert.equal(events.size, 11);
  assert.ok(order.every((at, i) => i === 0 || order[i - 1] < at));
  const tasks = table("일 | PR 생성");
  assert.deepEqual(tasks.map(row => row[0]), ["A", "B", "C"]);
  for (const [id, posted, tested, allowed, merged, checked, done, duration] of tasks) {
    assert.ok(assigned < time(posted) && time(posted) <= time(tested));
    assert.ok(time(tested) <= time(allowed) && time(allowed) <= time(merged));
    assert.ok(time(merged) <= Math.min(time(checked), time(done)));
    const end = Math.max(time(checked), time(done));
    assert.equal(end - assigned, Number(duration));
    if (id === "A") assert.ok(time(posted) > events.get("같은 A 재배정 요청"));
    else assert.ok(opened < time(merged) && end < opened + delay);
  }
  const waits = table("구간");
  for (const [, from, to, ms] of waits) assert.equal(time(to) - time(from), Number(ms));
  assert.equal(sum(waits.map(row => Number(row[4]))), 7);
  assert.equal(answer - opened, delay + 38);
  assert.equal(events.get("같은 A 재배정 요청") - events.get("첫 발신 차단"), 2321627);
  assert.equal(events.get("꺼진 채 다시 확인") - events.get("두 스위치 끄고 종료 확인"), 20946);
});

test("공통 배정과 의도적 지연을 한 번씩만 계산한다", () => {
  const tasks = table("일 | PR 생성");
  const ends = tasks.map(row => Math.max(time(row[5]), time(row[6])));
  const ledger = tasks.map(row => time(row[6]));
  const joined = times => assigned - start + sum(times.map(at => at - assigned));
  const wall = Math.max(...ends) - start;
  const raw = joined(ends);
  const serial = raw - delay;
  const estimate = joined(ledger) - delay;
  const actual = Math.max(...ledger) - start;
  assert.deepEqual(table("계산").map(row => Number(row[1])), [
    wall, raw, delay, serial, serial - wall, estimate, actual, estimate - actual,
  ]);
  assert.deepEqual([wall, serial, serial - wall], [4037865, 4680221, 642356]);
  assert.equal(((serial - wall) * 100 / serial).toFixed(2), "13.72");
  assert.ok(report.includes("고른 일 셋의 결과이고 늘 빠르다는 뜻이 아니다"));
  assert.ok(report.includes("‘사용자가 직접 선택’은 미충족"));
});

test("각 변경의 마지막 자동 리뷰가 끝난 뒤 병합했다", () => {
  const tasks = table("일 | PR 생성");
  for (const [id, from, review, ms, merge] of table("대상 | 게시")) {
    assert.ok(time(from) < time(review) && time(review) < time(merge));
    assert.equal(time(review) - time(from), Number(ms));
    const task = tasks.find(([name]) => name === id);
    if (!task) {
      assert.equal(id, "B의 CI 복구");
      assert.ok(time(merge) < time(tasks[1][1]));
      continue;
    }
    assert.equal(from, task[1]);
    assert.equal(merge, task[4]);
    assert.ok(time(review) < time(task[3]));
  }
});

// 한 번이라도 검사가 돈 실제 초의 집합을 만든다. 묶음별 합과 동시에 돌린 초를 구분한다.
test("CI는 겹치는 시간을 한 번만 센다", () => {
  const all = new Set();
  const tasks = new Set();
  let total = 0;
  for (const [group, from, to, seconds] of table("묶음")) {
    const repair = group === "제품 보완";
    assert.equal(time(to) - time(from), Number(seconds) * 1000);
    if (!repair) total += Number(seconds);
    for (let t = time(from); t < time(to); t += 1000) {
      all.add(t);
      if (!repair) tasks.add(t);
    }
  }
  const during = [...tasks].filter(t => opened <= t && t + 1000 <= answer);
  assert.deepEqual([total, total - tasks.size, tasks.size, during.length, all.size], [607, 24, 583, 289, 2049]);
});

test("전송 전 차단은 예산에서 차감하고 실제 전송은 응답과 대조한다", () => {
  const sent = table("일 | 전송 예산 차감");
  assert.deepEqual(sent.map(row => row[0]), ["A", "B", "C"]);
  for (const [, attempted, posted, confirmed, from, to] of sent) {
    assert.ok(Number(attempted) >= Number(posted));
    assert.equal(Number(posted), 1);
    assert.equal(posted, confirmed);
    assert.ok(time(from) < time(to));
  }
  const posted = time(sent[0][4]);
  assert.ok(events.get("같은 A 재배정 요청") < posted && posted < events.get("A 후속 지시 차단"));
  assert.equal(sum(sent.map(row => Number(row[1]))), 3 + 2);
  const lookups = sum([2, 33, 19, 22]);
  assert.equal(lookups, sum([22, 19, 19, 16]));
  assert.ok(report.includes(`전송 예산 5/6회, 조회 ${lookups}/120회`));
});

test("측정한 모델 호출의 입력과 출력만 합치고 비용 미상도 시도에 남긴다", () => {
  const matrix = table("구분");
  assert.deepEqual(matrix.map(row => row[0]), ["공통 분리", "A", "B", "C", "독립 검토", "합계"]);
  const rows = matrix.map(row => row.slice(1).map(Number));
  const total = rows.pop();
  for (const [tries, known, input, cached, output, reasoning, tokens] of rows) {
    assert.ok(tries >= known && input >= cached && output >= reasoning);
    assert.equal(tokens, input + output);
  }
  assert.deepEqual(total, total.map((_, i) => sum(rows.map(row => row[i]))));
  assert.deepEqual(total, [30, 27, 350550, 21632, 13535, 4437, 364085, 334038]);
  assert.equal(total[0], 25 + 1 + 2 + 2);
  assert.equal(total[6], 348925 + 15160);
  assert.ok(report.includes(`모델 ${total[0]}/64회`));
});
