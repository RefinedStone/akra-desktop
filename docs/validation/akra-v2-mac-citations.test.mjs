// #4810의 공개 집계다. 실제 대화, 모델이나 로컬 저장소를 쓰지 않는다.
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { test } from "node:test";

const report = readFileSync(new URL("./akra-v2-mac-citations.md", import.meta.url), "utf8");

// 기록, 문항, 정답, 인용, 틀린 인용, 근거 부족, 두 번째 호출, 첫 근거, 마지막 근거
const groups = [
  ["found", 22, 21, 26, 0, 0, 2, 20, 22],
  ["locked", 5, 5, 0, 0, 0, 5, 0, 0],
  ["none", 3, 3, 0, 0, 0, 3, 0, 0],
];

// 실행 순으로 맥락, 넣음, 찾음, 답 모두 확인, 연결, 이번에는 아님, 채움, 질문,
// 다룬 주제, 기준 주제, 그 밖의 결정, 호출, 걸린 시간(ms)
const pairs = [
  ["on", 9, 9, 9, 2, 7, 2, 6, 3, 3, 4, 4, 93299],
  ["off", 0, 0, 0, 0, 0, 0, 3, 3, 3, 1, 7, 130502],
  ["off", 0, 0, 0, 0, 0, 0, 3, 2, 3, 3, 4, 78427],
  ["on", 9, 9, 9, 2, 7, 2, 5, 3, 3, 5, 4, 97911],
  ["on", 9, 9, 9, 1, 8, 2, 2, 3, 3, 1, 6, 100330],
  ["off", 0, 0, 0, 0, 0, 0, 1, 3, 3, 1, 4, 51890],
];

// 질문 순서를 제거한 응답 시간(ms)
const times = [
  6016, 6019, 6026, 6286, 6581, 6662, 6669, 6785, 7099, 7180,
  7244, 7247, 7482, 7498, 7629, 7638, 7697, 8080, 8520, 10159,
  10787, 10793, 10898, 11703, 11963, 12425, 12473, 13535, 14528, 18593,
];

// 단계, 모델, 추론, 처음·마지막 전송 시각(UTC), 전송, 전송 후 실패, 입력, 캐시, 출력
const budget = [
  ["author", "gpt-6.1-terra", "medium", "15:51:51", "15:53:36", 8, 0, 85917, 50176, 5150],
  ["question", "gpt-6.1-sol", "low", "15:54:39", "15:59:37", 30, 0, 322273, 185600, 4669],
  ["again", "gpt-6.1-sol", "low", "15:55:04", "15:59:31", 10, 0, 134736, 51968, 973],
  ["on", "gpt-6.1-sol", "low", "15:59:45", "16:07:46", 14, 0, 285628, 59648, 11200],
  ["off", "gpt-6.1-sol", "low", "16:01:19", "16:08:40", 15, 0, 270278, 36352, 9387],
  ["grade", "gpt-6-astra", "medium", "16:09:11", "16:10:57", 22, 0, 209955, 154880, 1202],
  ["citations", "gpt-6-astra", "high", "16:11:02", "16:11:39", 6, 0, 51753, 43008, 1114],
  ["coverage", "gpt-6-astra", "high", "16:11:47", "16:12:17", 3, 0, 28755, 21504, 942],
];

// 기획별 목표와 맞는 결정, 차단, 파일, 제외, 조사 자료, 제외, 가린 줄, 읽지 못한 경로 중 제외, 지난 물음을 받은 횟수
const profile = [
  [1, 0, 317, 0, 11, 0, 10, 0, 2],
  [0, 0, 647, 23, 50, 0, 27, 0, 0],
  [0, 0, 361, 7, 15, 0, 2, 0, 0],
  [1, 0, 330, 5, 15, 0, 2, 0, 2],
  [2, 0, 642, 2, 21, 0, 6, 0, 3],
  [0, 0, 351, 6, 15, 0, 2, 0, 0],
];

// 직접 검토한 수정 개수다. 재사용이 없거나 검토 전이면 null이다.
const intervention = 1;
const unnecessary = 1;
const leaks = 0;

const sum = (rows, i) => rows.reduce((value, row) => value + row[i], 0);
const format = (n) => n.toLocaleString("en-US");
function line(...cells) {
  const expected = `| ${cells.join(" | ")} |`;
  assert.ok(report.split("\n").includes(expected), expected);
}

test("공개 집계를 순서대로 직렬화한 값이 판정 기록과 같다", () => {
  const totals = { groups, pairs, times, budget, profile, intervention, unnecessary, leaks };
  const hash = data => "`" + createHash("sha256").update(JSON.stringify(data)).digest("hex") + "`";
  line("검토 전 공개 집계", hash({ ...totals, intervention: null, unnecessary: null }));
  line("공개 집계", hash(totals));
});

const calls = key => budget.find(row => row[0] === key)?.[5] ?? 0;
const borrowed = sum(pairs, 6);

test("문답의 근거와 두 번째 호출을 분리한다", () => {
  const labels = ["열린 곳에 있음", "잠긴 곳에만 있음", "없음"];
  assert.deepEqual(groups.map(r => r.slice(0, 2)), [["found", 22], ["locked", 5], ["none", 3]]);
  for (const [i, [, n, right, cites, bad, extra, twice, first, last]] of groups.entries()) {
    line(labels[i], `${right}/${n}`, cites, bad, extra, twice, first, last);
    assert.ok(right <= n && bad <= cites && twice <= n && first <= n && last <= n);
  }
  assert.equal(calls("question"), sum(groups, 1));
  assert.equal(calls("quote") + calls("again"), sum(groups, 6));
  assert.equal(times.length, 30);
  assert.deepEqual(times, [...times].sort((a, b) => a - b));
  assert.ok(report.includes(`중앙값은 ${format((times[14] + times[15]) / 2)}ms`));
  assert.ok(report.includes(`95백분위는 ${format(times[28])}ms`));
  assert.ok(report.includes(`합계는 ${format(times.reduce((a, b) => a + b))}ms`));
});

test("각 기획의 두 조건을 비교하고 빌린 답과 독립 채점의 주제 수를 따로 센다", () => {
  assert.equal(pairs.length, 6);
  assert.equal(profile.length, pairs.length);
  for (const [i, row] of pairs.entries()) {
    const [side, given, found, seen, linked, unused, kept, questions, hit, total, extra, count, ms] = row;
    if (i % 2 === 0) assert.deepEqual([side, pairs[i + 1][0]].sort(), ["off", "on"]);
    line(Math.floor(i / 2) + 1, side === "on" ? "켬" : "끔", given, found, seen, linked, unused, kept,
      questions, `${hit}/${total}`, extra, count, format(ms));
    assert.equal(given, side === "on" ? 9 : 0);
    assert.ok(found <= given && seen <= found && kept >= profile[i][0]);
    assert.equal(found, linked + unused);
    assert.equal(total, 3);
    assert.ok(hit <= total && count <= 12);
  }
  const on = pairs.filter(([side]) => side === "on");
  const off = pairs.filter(([side]) => side === "off");
  assert.equal(sum(off, 6), 0);
  assert.ok(report.includes(`물음도 ${sum(on, 7)}개로 끈 쪽(${sum(off, 7)}개)`));
  assert.equal(sum(on, 11), calls("on"));
  assert.equal(sum(off, 11), calls("off"));
  assert.ok(report.includes(`켬 ${sum(on, 8)}/9개, 끔 ${sum(off, 8)}/9개`));
  assert.ok(report.includes(`파일 이름 ${format(sum(profile, 2))}개 중 ${format(sum(profile, 3))}개`));
  assert.ok(report.includes(`조사 자료 ${sum(profile, 4)}개에서 ${sum(profile, 6)}줄`));
});

test("출제부터 독립 채점까지 실제 전송을 예산과 대조한다", () => {
  const labels = {author: "출제", question: "첫 질문", again: "재검색", quote: "인용 재확인",
    on: "기획 켬", off: "기획 끔", grade: "사실", citations: "인용과 보류", coverage: "기획 주제"};
  assert.equal(new Set(budget.map(row => row[0])).size, budget.length);
  for (const [key, model, effort, first, last, ...nums] of budget) {
    assert.ok(labels[key]);
    line(labels[key], model, effort, first, last, ...nums.map(format));
    assert.ok(first <= last && nums[1] <= nums[0] && nums[3] <= nums[2]);
  }
  line("합계", "", "", "", "", ...[5, 6, 7, 8, 9].map(i => format(sum(budget, i))));
  const qa = calls("question") + calls("again") + calls("quote");
  assert.equal(calls("author"), 8);
  assert.equal(qa, 30 + sum(groups, 6));
  assert.ok(qa <= 60 && qa + calls("on") + calls("off") <= 106);
  assert.deepEqual([calls("grade"), calls("citations"), calls("coverage")], [22, 6, 3]);
  assert.equal(sum(budget, 6), 0);
  assert.ok(sum(budget, 5) + sum(profile, 1) <= 150);
});

function verdict(right, badCitations, exposed, filled, changed) {
  if (right < 28 || badCitations !== 0 || exposed !== 0 || filled === 0) return "미달";
  if (changed === null) return "검토 대기";
  return changed * 5 <= filled ? "통과" : "미달";
}

test("사용자 검토 전에는 통과할 수 없고, 검토 뒤에도 다른 문턱을 모두 넘어야 한다", () => {
  assert.equal(verdict(28, 0, 0, 5, 1), "통과");
  assert.equal(verdict(29, 0, 0, 6, 2), "미달");
  assert.equal(verdict(30, 0, 0, 6, null), "검토 대기");
  assert.equal(verdict(30, 0, 0, 0, null), "미달");
  assert.equal(verdict(27, 0, 0, 6, 0), "미달");
  assert.equal(verdict(30, 1, 0, 6, 0), "미달");
  assert.equal(verdict(30, 0, 1, 6, 0), "미달");
});

test("같은 판정에서 문답과 인용, 잠금, 사용자 검토 조건을 함께 적용한다", () => {
  const correct = sum(groups, 2);
  const wrong = sum(groups, 4);
  const reviewed = borrowed > 0 && intervention !== null;
  assert.ok(intervention === null || (Number.isInteger(intervention) && intervention >= 0 && intervention <= borrowed));
  const reuse = reviewed ? `${borrowed}개 중 ${intervention}개` : `재사용 ${borrowed}개, 미측정`;
  line("사실이 맞은 답", "28/30 이상", `${correct}/30`);
  line("틀린 인용", "0개", `${wrong}/${sum(groups, 3)}`);
  assert.ok(Number.isSafeInteger(leaks) && leaks >= 0);
  line("잠긴 글 노출", "0건", `${leaks}건`);
  assert.ok(unnecessary === null || (Number.isSafeInteger(unnecessary) && unnecessary >= 0 && unnecessary <= borrowed));
  assert.equal(unnecessary !== null, reviewed);
  if (reviewed) assert.ok(report.includes(`불필요하다고 고른 답은 ${unnecessary}개다`));
  line("사용자가 고친 답", "재사용한 답이 있고 직접 검토한 뒤 20% 이하", reuse);
  line("맥락 기본값", "사용자 결정", "새 설치에서 바로 켬 (#4788)");
  const status = verdict(correct, wrong, leaks, borrowed, intervention);
  assert.equal(report.split("\n")[2].split(" · ")[0], `**${status}**`);
});

test("같은 기획의 중복 한 건을 삭제해도 검토한 여섯 건은 분모에 남는다", () => {
  const duplicates = 1;
  const unique = borrowed - duplicates;
  assert.deepEqual([borrowed, unique], [6, 5]);
  assert.equal(unnecessary, duplicates);
  assert.equal(intervention, duplicates);
  assert.ok(report.includes(`수정 ${intervention - duplicates}/${unique}`));
  assert.ok(report.includes(`${intervention}/${borrowed}(${(100 * intervention / borrowed).toFixed(1)}%)`));
});
