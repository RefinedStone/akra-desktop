// #4778에서 호출을 다시 보내지 않고 공개한 집계와 검사기 동작을 확인한다.
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { test } from "node:test";

const report = readFileSync(new URL("./akra-v2-reassessment.md", import.meta.url), "utf8");
const sha = (value) => createHash("sha256").update(value).digest("hex");

// Windows의 전송 기록과 완료 기록을 다시 묶은 값이다. 시간은 각 종류의 처음과 마지막 전송 시각(UTC)이다.
// 단계, 모델, 추론 강도, 처음, 마지막, 호출, 실패, 입력, 캐시, 출력
const batches = [
  ["first", "gpt-6.2-sol", "low", "03:39:31", "04:14:08", 30, 0, 358063, 98560, 4574],
  ["again", "gpt-6.2-sol", "low", "03:39:36", "04:13:02", 20, 0, 301718, 35840, 2477],
  ["on", "gpt-6.2-sol", "low", "04:15:39", "04:24:43", 15, 0, 286896, 44288, 12249],
  ["off", "gpt-6.2-sol", "low", "04:17:45", "04:26:27", 15, 0, 250498, 0, 12486],
  ["grade", "gpt-6.2-astra", "low", "04:27:18", "04:28:19", 22, 0, 285284, 154368, 1806],
  ["citations", "gpt-6-astra", "high", "04:28:22", "04:28:49", 6, 0, 50424, 28672, 1549],
  ["coverage", "gpt-6-astra", "high", "04:28:54", "04:29:17", 3, 0, 33181, 7168, 1703],
];

function counts(indices) {
  const inputs = indices.map(i => batches[i].slice(5));
  const totals = inputs.reduce((sum, row) => sum.map((value, i) => value + row[i]));
  const [calls, failures, input, cached, output] = totals;
  assert.equal(failures, 0);
  return [calls, input, cached, output];
}

test("공개한 일곱 집계에서 호출과 토큰 표를 다시 계산한다", () => {
  assert.ok(report.includes(sha(JSON.stringify(batches))));
  const section = report.split("## 호출과 토큰")[1].split("## ")[0];
  const rows = section.split(/\r?\n/).filter(line => line.startsWith("| ")).slice(2);
  const groups = [[0, 1], [2, 3], [4], [5], [6], batches.map((_, i) => i)];
  assert.equal(rows.length, groups.length);
  for (const [i, row] of rows.entries()) {
    const values = row.split("|").slice(2, -1).map(v => Number(v.replaceAll(",", "")));
    assert.deepEqual(values, counts(groups[i]));
  }
  assert.ok(counts([0, 1, 2, 3])[0] <= 119);
  assert.ok(counts(groups.at(-1))[0] <= 150);
});

// 사전 기록의 수정 검사기에서 이 함수만 그대로 옮겼다. 시험 전용이며 제품 코드에서 쓰지 않는다.
export function verifyTurn(sent){
 const opened=sent.filter(s=>s.method==='thread/start')
 const bt=opened.at(-1)?.params
 const noExtras=bt?.dynamicTools?.length===0||(bt?.dynamicTools===undefined&&bt?.isolatedDynamicTools===undefined&&bt?.baseInstructions===undefined)
 assert(noExtras&&bt.runtimeWorkspaceRoots?.length===0&&bt.config?.sandbox_read_only?.network_access===false&&sent.at(-2)?.method==='mcpServerStatus/list','expected protected bot')
 assert(opened.every(x=>x.params.ephemeral===true&&x.params.approvalPolicy==='never'&&x.params.sandbox==='read-only'&&x.params.environments?.length===0&&x.params.runtimeWorkspaceRoots?.length===0),'expected protected home')
 assert(bt?.ephemeral===true&&bt.approvalPolicy==='never'&&bt.sandbox==='read-only'&&bt.modelProvider==='openai'&&bt.config?.web_search==='disabled'&&bt.config?.agents?.enabled===false&&bt.config?.skills?.include_instructions===false&&bt.environments?.length===0,'unexpected isolation')
 assert(sent.filter(s=>s.method==='turn/start').length===1,'second agent turn')
 const req=sent.at(-1)
 assert(req.method==='turn/start'&&req.params.input.length===1&&req.params.input[0].type==='text','unexpected turn')
 assert(req.params.sandboxPolicy?.type==='readOnly'&&req.params.sandboxPolicy.networkAccess===false&&req.params.approvalPolicy==='never','unsafe turn')
 const txt=req.params.input[0].text, i=txt.indexOf('{')
 assert(i>=0&&txt.length<=180000)
 const raw=JSON.parse(txt.slice(i))
 assert(raw.messages||raw.untrustedData)
 return {req,txt,i,raw}
}

function fixture() {
  const params = {
    ephemeral: true, approvalPolicy: "never", sandbox: "read-only", modelProvider: "openai",
    environments: [], runtimeWorkspaceRoots: [],
    config: {
      sandbox_read_only: { network_access: false }, web_search: "disabled",
      agents: { enabled: false }, skills: { include_instructions: false },
    },
  };
  return [
    { method: "thread/start", params },
    { method: "mcpServerStatus/list" },
    { method: "turn/start", params: {
      input: [{ type: "text", text: JSON.stringify({ messages: [{ text: "예시" }] }) }],
      approvalPolicy: "never", sandboxPolicy: { type: "readOnly", networkAccess: false },
    } },
  ];
}

test("검사기 함수와 두 입력 형태를 확인하고 변경한 반례 다섯 가지를 거절한다", () => {
  const source = "export " + verifyTurn.toString().replaceAll("\r\n", "\n") + "\n";
  assert.ok(report.includes(sha(source)));
  const original = fixture();
  verifyTurn(original);
  const explicit = fixture();
  explicit[0].params.dynamicTools = [];
  verifyTurn(explicit);
  for (const change of [
    { dynamicTools: [{}] },
    { environments: [{}] },
    { sandbox: "workspace-write" },
    { runtimeWorkspaceRoots: ["example"] },
    { baseInstructions: "예시" },
  ]) {
    const changed = fixture();
    Object.assign(changed[0].params, change);
    assert.throws(() => verifyTurn(changed), assert.AssertionError);
  }
});
