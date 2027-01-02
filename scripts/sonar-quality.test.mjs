import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync, existsSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { execFileSync } from "node:child_process";
import { runInNewContext } from "node:vm";

const workflow = readFileSync(new URL("../.github/workflows/sonar-quality.yml", import.meta.url), "utf8");
const props = Object.fromEntries(readFileSync(new URL("../sonar-project.properties", import.meta.url), "utf8")
  .split(/\r?\n/).filter(line => line && !line.startsWith("#")).map(line => line.split(/=(.*)/s).slice(0, 2)));
const condition = name => {
  const block = workflow.split("  " + name + ":\n")[1];
  return block.match(/    if: >-\n([\s\S]*?)\n    runs-on:/)[1].trim().replace(/\s+/g, " ");
};
const scan = condition("scan");
const skipped = condition("skipped");
const repository = "RefinedStone/akra-desktop";
const event = ({kind="pull_request", action="synchronize", changes, base="dev", mode="multi", draft=false,
  fork=false, privateRepo=false, actor="member", author="member", repo=repository, number=42, runId="100"}={}) => ({
  github: { repository: repo, actor, event_name: kind, run_id: runId, base_ref: kind==="pull_request"?base:"",
    ref: kind==="pull_request"?"refs/pull/"+number+"/merge":"refs/heads/"+base,
    event: { repository:{private:privateRepo}, ...(kind==="pull_request" ? {
      action, ...(changes === undefined ? {} : {changes}),
      pull_request:{number,draft,head:{repo:{full_name:fork?"fork/repo":repo}},user:{login:author}}
    } : {}) }},
  vars: {AKRA_SONAR_MODE:mode},
  cancelled: () => false,
  format: (template,...values) => template.replace(/\{(\d+)\}/g,(_match,index)=>String(values[Number(index)]))
});

// Evaluate the checked-in expressions, not a second eligibility implementation.
// Contexts use canonical JSON values. Guarded missing-property/object checks have
// the same truthiness here and in GitHub expressions; actionlint validates syntax.
const groupTemplate = workflow.match(/^  group: >-\n([\s\S]*?)\n  cancel-in-progress:/m)[1].trim().replace(/\s+/g," ");
const metadataOnly = workflow.match(/^          METADATA_ONLY: \$\{\{ (.+) \}\}$/m)[1];
const concurrencyGroup = input => groupTemplate.replace(/\$\{\{([\s\S]*?)\}\}/g,
  (_match,expression)=>String(runInNewContext(expression,event(input),{timeout:5_000})));

// GitHub's edited schema: title/body are objects even when their previous text
// is empty; base is an object containing ref.from and sha.from.
// https://github.com/octokit/webhooks/blob/aa80c24a3f55354465b8b1438d33dd5602956d0d/payload-schemas/api.github.com/pull_request/edited.schema.json
const metadataEdits = [
  ["title edit",{action:"edited",changes:{title:{from:"old title"}}}],
  ["body edit",{action:"edited",changes:{body:{from:"old body"}}}],
  ["empty previous title",{action:"edited",changes:{title:{from:""}}}],
  ["empty previous body",{action:"edited",changes:{body:{from:""}}}],
  ["title and body edit",{action:"edited",changes:{title:{from:"old title"},body:{from:"old body"}}}],
  ["body text resembling base metadata",{action:"edited",changes:{body:{from:'{"base":{"ref":{"from":"dev"}}}'}}}],
];
const retarget = {ref:{from:"prerelease"},sha:{from:"a".repeat(40)}};
const sourceEvents = [
  ["base retarget",{action:"edited",changes:{base:retarget}},true],
  ["base retarget with body",{action:"edited",changes:{base:retarget,body:{from:""}}},true],
  ["base retarget to prerelease",{action:"edited",base:"prerelease",
    changes:{base:{ref:{from:"dev"},sha:{from:"b".repeat(40)}}}},true],
  ["empty base object with body",{action:"edited",changes:{base:{},body:{from:""}}},true],
  ["ref-only base object with body",{action:"edited",changes:{base:{ref:{from:"dev"}},body:{from:""}}},true],
  ["sha-only base object with body",{action:"edited",changes:{base:{sha:{from:"a".repeat(40)}},body:{from:""}}},true],
  ["edited without changes",{action:"edited"},true],
  ["edited with null changes",{action:"edited",changes:null},true],
  ["edited with empty changes",{action:"edited",changes:{}},true],
  ["synchronize with body changes",{action:"synchronize",changes:{body:{from:""}}},true],
  ["ready with body changes",{action:"ready_for_review",changes:{body:{from:""}}},true],
  ["converted to draft with body changes",{action:"converted_to_draft",draft:true,changes:{body:{from:""}}},false],
  ["reopened PR",{action:"reopened"},true],
];
const fixtures = [
  ...metadataEdits.map(([name,input])=>[name,input,false,true]),
  ...sourceEvents,
  ["multi dev PR",{},true],
  ["multi prerelease PR",{base:"prerelease"},true],
  ["free dev PR",{mode:"free"},false],
  ["free prerelease PR",{mode:"free",base:"prerelease"},true],
  ["disabled",{mode:"disabled"},false],
  ["unset",{mode:""},false],
  ["unknown",{mode:"other"},false],
  ["fork",{fork:true},false],
  ["draft",{draft:true},false],
  ["Dependabot actor",{actor:"dependabot[bot]"},false],
  ["Dependabot author",{author:"dependabot[bot]"},false],
  ["private transition",{privateRepo:true},false],
  ["other repository",{repo:"other/repo"},false],
  ["retired repository name",{repo:"RefinedStone/codex-exec-loop"},false],
  ["multi dev push",{kind:"push"},true],
  ["free dev push",{kind:"push",mode:"free"},false],
  ["free prerelease push",{kind:"push",base:"prerelease",mode:"free"},true],
  ["multi main push",{kind:"push",base:"main"},false],
  ["manual dev",{kind:"workflow_dispatch"},true],
  ["manual feature branch",{kind:"workflow_dispatch",base:"feature"},false],
];
for (const [name,input,expected,isMetadata=false] of fixtures) test(name,()=>{
  const context=event(input);
  assert.equal(runInNewContext(scan,context,{timeout:5_000}),expected);
  assert.equal(runInNewContext(skipped,context,{timeout:5_000}),!expected);
  assert.equal(runInNewContext(metadataOnly,context,{timeout:5_000}),isMetadata?"true":"false");
});

test("metadata edits cannot replace a running or pending source analysis",()=>{
  assert.match(workflow,/^  cancel-in-progress: true$/m);
  const running=concurrencyGroup({action:"opened",runId:"101"});
  const pending=concurrencyGroup({action:"synchronize",runId:"102"});
  assert.equal(running,"sonar-pr-42");
  assert.equal(pending,running);
  for(const [name,input] of metadataEdits) {
    const edited=concurrencyGroup({...input,runId:"103"});
    assert.equal(edited,"sonar-metadata-pr-42-run-103",name);
    assert.notEqual(edited,running,name);
    assert.notEqual(edited,pending,name);
    assert.notEqual(edited,concurrencyGroup({...input,runId:"104"}),name);
  }
});
test("retarget, source updates and draft transitions keep the same PR cancellation group",()=>{
  for(const [name,input] of sourceEvents) assert.equal(concurrencyGroup(input),"sonar-pr-42",name);
  assert.equal(concurrencyGroup({number:43}),"sonar-pr-43");
});
test("push and manual runs keep the existing branch cancellation groups",()=>{
  for(const kind of ["push","workflow_dispatch"]) {
    assert.equal(concurrencyGroup({kind}),"sonar-branch-refs/heads/dev");
    assert.equal(concurrencyGroup({kind,base:"prerelease"}),"sonar-branch-refs/heads/prerelease");
  }
});

// Run the checked-in summary step with the same shell flags as its Linux runner.
const receiptStep = workflow.split("      - name: Record advisory evidence\n")[1]
  .split("        run: |\n")[1].split("\n  skipped:")[0].replace(/^ {10}/gm, "");
const receiptFixture = [
  'curl() {',
  '  local authorization',
  '  IFS= read -r authorization',
  '  [[ "$authorization" == "Authorization: Bearer fixture-token" ]] || return 98',
  '  printf "%s %s\\n" "${@: -3:1}" "${@: -1}" >> "$RECEIPT_TRACE"',
  '  case "${@: -1}" in',
  '    id=fixture-task)',
  '      if [[ "$COMPUTE_EXIT" != 0 ]]; then return "$COMPUTE_EXIT"; fi',
  '      printf \'%s\\n\' "$COMPUTE_RESPONSE" ;;',
  '    analysisId=fixture-analysis)',
  '      if [[ "$QUALITY_EXIT" != 0 ]]; then return "$QUALITY_EXIT"; fi',
  '      echo \'{"projectStatus":{"status":"OK"}}\' ;;',
  '    *) return 99 ;;',
  '  esac',
  '}',
  'sleep() { printf "sleep %s\\n" "$1" >> "$RECEIPT_TRACE"; }',
].join("\n");
const taskLookup = "https://sonarcloud.io/api/ce/task id=fixture-task";
const qualityLookup = "https://sonarcloud.io/api/qualitygates/project_status analysisId=fixture-analysis";
const fixtureProject = "fixture-project";
const receiptCases = [
  { name: "compute completes", calls: [taskLookup, qualityLookup], gate: "OK" },
  { name: "compute stays pending", state: "PENDING",
    calls: [taskLookup, "sleep 5", taskLookup, "sleep 5", taskLookup], gate: "COMPUTE_TIMEOUT" },
  { name: "compute API request times out", computeExit: "28", calls: [taskLookup], gate: "API_TIMEOUT" },
  { name: "quality API request times out", qualityExit: "28", calls: [taskLookup, qualityLookup], gate: "API_TIMEOUT" },
  { name: "API rejects request", computeExit: "22", calls: [taskLookup], gate: "API_ERROR" },
  { name: "compute fails", state: "FAILED", calls: [taskLookup], gate: "COMPUTE_FAILED" },
  { name: "the task belongs to another project", project: "other-project", calls: [taskLookup], gate: "UNKNOWN" },
  { name: "source becomes stale after a timeout", computeExit: "28", calls: [taskLookup], stale: true },
];

for (const scenario of receiptCases) {
  test(`advisory receipt when ${scenario.name}`, { skip: process.platform !== "linux" }, t => {
    const temp = mkdtempSync(join(tmpdir(), "akra-sonar-receipt-"));
    t.after(() => rmSync(temp, { recursive: true, force: true }));
    writeFileSync(join(temp, "akra-sonar-report-task.txt"), "ceTaskId=fixture-task\n");
    writeFileSync(join(temp, "akra-sonar-source-status.sh"),
      'printf "identity %s\\n" "$1" >> "$RECEIPT_TRACE"\nprintf "%s\\n" "$SOURCE_STATUS"\n');
    const summaryPath = join(temp, "summary.md");
    const tracePath = join(temp, "calls");
    const output = execFileSync("bash", ["-e", "-o", "pipefail", "-c", `${receiptFixture}\n${receiptStep}`], {
      encoding: "utf8",
      timeout: 3000,
      env: {
        PATH: process.env.PATH, RUNNER_TEMP: temp, GITHUB_STEP_SUMMARY: summaryPath, RECEIPT_TRACE: tracePath,
        SONAR_API_TOKEN: "fixture-token", SONAR_MODE: "multi", SOURCE_SHA: "a".repeat(40), BASE_REF: "dev",
        PR_NUMBER: "42", SCAN_OUTCOME: "success", EXPECTED_PROJECT: fixtureProject,
        SOURCE_STATUS: scenario.stale ? "stale" : "current",
        COMPUTE_EXIT: scenario.computeExit ?? "0", QUALITY_EXIT: scenario.qualityExit ?? "0",
        COMPUTE_RESPONSE: JSON.stringify({ task: {
          id: "fixture-task", componentKey: scenario.project ?? fixtureProject,
          status: scenario.state ?? "SUCCESS", analysisId: "fixture-analysis",
        } }),
      },
    });
    assert.deepEqual(readFileSync(tracePath, "utf8").trimEnd().split("\n"), [...scenario.calls, "identity receipt"]);
    assert.equal(readFileSync(summaryPath, "utf8"), output);
    assert.match(output, /Scan step: success/);
    assert.doesNotMatch(output, /fixture-token/);
    if (scenario.stale) {
      assert.match(output, /Source identity: `stale`/);
      assert.match(output, /Server Quality Gate omitted/);
      assert.doesNotMatch(output, /Compute task:|Server Quality Gate \(advisory\):/);
    } else {
      assert.match(output, /Source identity: `current`/);
      assert.ok(output.includes(`Server Quality Gate (advisory): \`${scenario.gate}\``));
    }
  });
}

const clippy = condition("clippy");
for (const [name,input,expected] of [
  ["multi dev push",{kind:"push"},true],
  ["multi prerelease push",{kind:"push",base:"prerelease"},true],
  ["free dev push",{kind:"push",mode:"free"},false],
  ["free prerelease push",{kind:"push",base:"prerelease",mode:"free"},true],
  ["multi main push",{kind:"push",base:"main"},false],
  ["disabled push",{kind:"push",mode:"disabled"},false],
  ["private push",{kind:"push",privateRepo:true},false],
  ["multi dev PR",{},false],
  ["manual dev",{kind:"workflow_dispatch"},false],
]) test("clippy "+name,()=>assert.equal(runInNewContext(clippy,event(input),{timeout:5_000}),expected));
test("Sonar scanner disables automatic Clippy execution",()=>{
  assert.equal(props["sonar.rust.clippy.enabled"],"false");
  assert.ok(!Object.hasOwn(props,"sonar.rust.clippy.enable"));
});
test("Clippy job runs build scripts without OIDC; scan waits for it but never requires it",()=>{
  const job=workflow.split("  clippy:\n")[1].split("\n  scan:\n")[0];
  assert.doesNotMatch(job,/id-token|sonarqube-auth-action|sonarqube-scan-action|actions\/cache@|actions\/cache\/save/);
  assert.match(job,/permissions:\n      contents: read\n/);
  // ci-cache.mjs plan rejects a missing profile; both values are part of the native rust-lint cache boundary.
  const native=readFileSync(new URL("../.github/workflows/native-pr-checks.yml", import.meta.url), "utf8");
  for (const line of ["CARGO_INCREMENTAL: 0","AKRA_CI_PROFILE: dev/test"]) { assert.match(native,new RegExp("\\n  "+line+"\\n")); assert.match(job,new RegExp("\\n      "+line+"\\n")); }
  assert.match(workflow,/  scan:\n    name: Sonar Scan \(advisory\)\n    needs: clippy\n/);
  assert.match(scan,/^!cancelled\(\) && /);
  assert.match(workflow,/needs\.clippy\.result == 'success'/);
  assert.match(job,/cargo clippy --workspace --locked --all-targets --all-features --message-format=json > "\$raw"/);
});
const cacheEvidenceStep = workflow.split("      - name: Record Clippy cache evidence\n")[1]
  .split("\n  scan:")[0];
const cacheEvidenceScript = cacheEvidenceStep.split("        run: |\n")[1].replace(/^ {10}/gm, "");

test("Clippy cache evidence is non-blocking and uses the raw restore outcomes", () => {
  assert.match(cacheEvidenceStep, /^        if: \$\{\{ !cancelled\(\) \}\}$/m);
  assert.match(cacheEvidenceStep, /^        continue-on-error: true$/m);
  for (const lane of ["registry", "target"]) {
    assert.ok(cacheEvidenceStep.includes("steps.clippy_" + lane + "_cache.outcome"));
    assert.ok(cacheEvidenceStep.includes("steps.clippy_" + lane + "_cache.outputs.cache-primary-key"));
    assert.ok(cacheEvidenceStep.includes("steps.clippy_" + lane + "_cache.outputs.cache-matched-key"));
    assert.ok(cacheEvidenceStep.includes("steps.clippy_" + lane + "_cache.outputs.cache-hit"));
  }
});

for (const [outcome, primary, matched, hit, expected, visibleKey = matched || "-"] of [
  ["success", "lint-head", "lint-head", "true", "exact"],
  ["success", "lint-head", "lint-older", "false", "fallback"],
  ["success", "lint-head", "", "", "no-match-reported"],
  ["failure", "lint-head", "", "", "error"],
  ["skipped", "", "", "", "not-run"],
  ["success", "", "", "", "unknown"],
  ["success", "lint-head", "lint-older", "true", "unknown"],
  ["success", "lint-head", "key with spaces", "false", "fallback", "-"],
]) {
  test("records Clippy target cache state: " + [outcome, primary, matched, hit].join("/"), t => {
    const temp = mkdtempSync(join(tmpdir(), "akra-clippy-cache-evidence-"));
    t.after(() => rmSync(temp, { recursive: true, force: true }));
    const path = join(temp, "summary.md");
    const sha = "a".repeat(40);
    const output = execFileSync("bash", ["-e", "-o", "pipefail", "-c", cacheEvidenceScript], {
      encoding: "utf8", timeout: 3000,
      env: {
        ...process.env,
        GITHUB_STEP_SUMMARY: path, GITHUB_SHA: sha, GITHUB_RUN_ID: "2100", GITHUB_RUN_ATTEMPT: "2",
        REGISTRY_OUTCOME: "success", REGISTRY_PRIMARY: "reg-head",
        REGISTRY_MATCHED: "reg-head", REGISTRY_HIT: "true",
        TARGET_OUTCOME: outcome, TARGET_PRIMARY: primary, TARGET_MATCHED: matched, TARGET_HIT: hit,
      },
    });
    assert.equal(readFileSync(path, "utf8"), output);
    assert.ok(output.includes("Commit: " + sha + " · run: 2100 · attempt: 2"));
    assert.ok(output.includes("| registry | exact | reg-head | reg-head |"));
    assert.ok(output.includes("| target | " + expected + " | " + (primary || "-") + " | " + visibleKey + " |"));
  });
}

test("skip and scan are complementary; only scan has OIDC",()=>{
  assert.equal(skipped,"!("+scan+")");
  assert.equal((workflow.match(/id-token: write/g)||[]).length,1);
  assert.match(workflow,/permissions: \{\}/);
  assert.doesNotMatch(workflow,/pull_request_target|secrets\.SONAR_TOKEN|sonar\.qualitygate\.wait=true/);
  assert.match(workflow,/persist-credentials: false/);
  assert.match(workflow,/fetch-depth: 0/);
  assert.match(workflow,/sonar\.scm\.revision=\$\{\{ github\.event\.pull_request\.head\.sha \|\| github\.sha \}\}/);
  for (const [,ref] of workflow.matchAll(/uses: [^@\s]+@([^\s]+)/g)) assert.match(ref,/^[0-9a-f]{40}$/);
});
function matches(path, pattern) {
  const escaped = pattern.replace(/[.+^${}()|[\]\\]/g,"\\$&")
    .replace(/\*\*\//g,"\u0001").replace(/\*\*/g,"\u0002").replace(/\*/g,"[^/]*")
    .replace(/\u0001/g,"(?:.*/)?").replace(/\u0002/g,".*");
  return new RegExp("^"+escaped+"$").test(path);
}
const inRoots=(path,roots)=>roots.split(",").some(root=>path.startsWith(root+"/"));
const any=(path,patterns)=>patterns.split(",").some(pattern=>matches(path,pattern));
const isTest=path=>inRoots(path,props["sonar.tests"]) && any(path,props["sonar.test.inclusions"]) && !any(path,props["sonar.test.exclusions"]);
const isSource=path=>inRoots(path,props["sonar.sources"]) && !any(path,props["sonar.exclusions"]) && !any(path,props["sonar.test.inclusions"]);
test("tracked inventory has disjoint source and test classification",()=>{
  for(const root of (props["sonar.sources"]+","+props["sonar.tests"]).split(",")) assert.ok(existsSync(new URL("../"+root,import.meta.url)),root);
  const tracked=execFileSync("git",["ls-files","-z"],{encoding:"utf8",maxBuffer:4*1024*1024}).split("\0").filter(Boolean);
  const sources=tracked.filter(isSource), tests=tracked.filter(isTest);
  assert.ok(sources.length>1000); assert.ok(tests.length>100);
  for(const path of sources) assert.ok(!isTest(path),path);
  for(const path of sources) assert.ok(!path.includes("/generated/"),path);
  for (const path of ["src/lib.rs","crates/native/src/lib.rs","scripts/ci-dev-run.mjs",".github/workflows/dev-pr-checks.yml"]) assert.ok(isSource(path),path);
  for (const path of ["tests/architecture_boundaries.rs","desktop/test/gitStatus.test.ts","src/adapter/inbound/gateway/tests.rs","scripts/ci-cache.test.mjs"]) assert.ok(isTest(path),path);
  for (const path of ["desktop/src/shared/protocol/generated/v2/BlockReason.ts","artifacts/logs/data.json","desktop/test/fixtures/sample.json","src/secret.pem","src/.env"]) assert.ok(!isSource(path)&&!isTest(path),path);
  console.log("Tracked candidates:",{source:sources.length,test:tests.length,rust:sources.filter(p=>p.endsWith(".rs")).length,typescript:sources.filter(p=>/\.tsx?$/.test(p)).length});
});

test("S4036 exceptions are limited to the three reviewed CI files",()=>{
  const prefix="sonar.issue.ignore.multicriteria";
  const ids=props[prefix].split(",");
  const paths=ids.map(id=>{
    assert.equal(props[prefix+"."+id+".ruleKey"],"javascript:S4036");
    return props[prefix+"."+id+".resourceKey"];
  });
  assert.deepEqual(paths.sort(),["scripts/ci-quality-actionlint.mjs","scripts/ci-quality-bench.mjs","scripts/ci-quality-zizmor.mjs"]);
  for(const path of paths) assert.ok(existsSync(new URL("../"+path,import.meta.url)),path);
  for(const path of ["scripts/new-ci-tool.mjs","scripts/ci-dev-run.mjs","scripts/ci-quality-cli.mjs","desktop/scripts/ci-quality-bench.mjs"]) assert.ok(!paths.some(pattern=>matches(path,pattern)),path);
});
