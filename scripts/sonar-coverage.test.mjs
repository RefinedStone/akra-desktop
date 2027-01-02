import test from "node:test";
import assert from "node:assert/strict";
import { normalizeLcov,readVerifiedCoverage } from "./sonar-coverage.mjs";
import { admitCoverageCache, STORAGE_CEILING_BYTES, NATIVE_HEADROOM_BYTES } from "./sonar-cache-admission.mjs";
import { manifestFor,REPOSITORY } from "./sonar-report.mjs";
import { mkdtempSync,readFileSync,writeFileSync,rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { execFileSync, spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";
const root=process.cwd();
const tracked=new Set(["src/lib.rs","src/types.rs","src/tests.rs","desktop/src/main/index.ts","desktop/src/shared/protocol/generated/foo.ts"]);
const context={root,tracked,lineCount:()=>10,kind:"rust-lcov"};
const rust="SF:src/lib.rs\nDA:1,1\nDA:2,0\nLF:2\nLH:1\nend_of_record\n";
const withoutTotals=text=>text.replace(/^L[FH]:\d+\n/gm,"");
test("normalizes absolute Rust and desktop-relative TS with distinct scope",()=>{
 assert.equal(normalizeLcov(rust.replace("src/lib.rs",join(root,"src/lib.rs")),context),withoutTotals(rust));
 const ts="SF:src/main/index.ts\nDA:1,0\nLF:1\nLH:0\nend_of_record\n";
 assert.equal(normalizeLcov(ts,{...context,kind:"ts-lcov"}),withoutTotals(ts).replace("SF:src/","SF:desktop/src/"));
});
test("llvm-cov totals that differ from DA lines do not reject the report",()=>{
 let mismatches=0;
 assert.equal(normalizeLcov(rust.replace("LF:2","LF:3").replace("LH:1","LH:2"),{...context,onRustTotalsMismatch:()=>{mismatches++;}}),withoutTotals(rust));
 assert.equal(mismatches,1);
});
test("TS producer rejects inconsistent or incomplete line totals and preserves canonical verification",()=>{
 const ts=rust.replace("src/lib.rs","desktop/src/main/index.ts");
 const ctx={...context,kind:"ts-lcov"};
 const sealed=normalizeLcov(ts,{...ctx,requireProducerTotals:true});
 assert.equal(sealed,withoutTotals(ts));
 assert.equal(normalizeLcov(sealed,ctx),sealed);
 for(const invalid of [ts.replace("LF:2","LF:100"),ts.replace("LH:1","LH:2"),ts.replace("DA:2,0\n",""),ts.replace("LH:1\n",""),ts.replace("LF:2\n",""),withoutTotals(ts)]) {
  assert.throws(()=>normalizeLcov(invalid,{...ctx,requireProducerTotals:true}),/line totals/);
 }
 assert.throws(()=>normalizeLcov(ts.replace("LF:2","LF:100"),ctx),/line totals/);
});
test("excludes named test/generated files, not real hit/miss data",()=>{
 assert.equal(normalizeLcov(rust+rust.replace("src/lib.rs","src/tests.rs"),context),withoutTotals(rust));
 assert.throws(()=>normalizeLcov(rust.replace("src/lib.rs","src/tests.rs"),context),/empty/);
});
test("accepts explicitly empty type-only records alongside measured lines, not all-empty reports",()=>{
 const empty="SF:src/tests.rs\nLF:0\nLH:0\nend_of_record\n";
 assert.equal(normalizeLcov(rust+empty,context),withoutTotals(rust));
 const typeOnly="SF:src/types.rs\nLF:0\nLH:0\nend_of_record\n";
 const sealed=normalizeLcov(rust+typeOnly,context);
 assert.equal(sealed,withoutTotals(rust));
 assert.equal(normalizeLcov(sealed,context),sealed);
 assert.throws(()=>normalizeLcov(rust.replace("src/lib.rs","src/lib.rs").replace(/DA:.*\n/g,"").replace("LF:2","LF:0").replace("LH:1","LH:0"),context),/empty/);
 const ts="SF:src/main/index.ts\nLF:0\nLH:0\nend_of_record\n";
 assert.throws(()=>normalizeLcov(ts,{...context,kind:"ts-lcov"}),/empty/);
});
test("rejects missing, malformed, duplicated, escaping or invalid line counts",()=>{
 for(const invalid of ["",rust+rust,rust.replace("DA:2,0","DA:20,0"),rust.replace("DA:2,0","DA:1,0"),rust.replace("src/lib.rs","../src/lib.rs"),rust.replace("src/lib.rs","src/untracked.rs"),rust.replace("end_of_record",""),rust.replace("DA:1,1","DA:1,-1"),rust.replace("DA:1,1","BOGUS:1")]) assert.throws(()=>normalizeLcov(invalid,context),invalid);
});
test("requires exact scope/suites/platform/attempt/digest; partial or tampered rejected",()=>{
 const identity={kind:"rust-lcov",repository:REPOSITORY,sourceSha:"a".repeat(40),sourceTreeSha:"b".repeat(40),runId:"42",runAttempt:"1",workflow:".github/workflows/sonar-coverage.yml",lane:"rust",event:"workflow_dispatch",ref:"refs/heads/dev",scope:"linux-host",target:"x86_64-unknown-linux-gnu",flags:["--workspace"],toolchain:{rustc:"1.95.0"},coveredPackages:["akra"],suites:["workspace"],excluded:["fixtures"],deferred:["Windows/macOS-only"]};
 const dir=mkdtempSync(join(tmpdir(),"sonar-coverage-"));
 try{
  const sealed=withoutTotals(rust);
  writeFileSync(join(dir,"report.lcov"),sealed);
  writeFileSync(join(dir,"manifest.json"),JSON.stringify(manifestFor(sealed,identity)));
  assert.equal(readVerifiedCoverage(dir,identity,context).toString(),sealed);
  for(const overrides of [{runAttempt:"2"},{sourceSha:"c".repeat(40)},{scope:"partial"},{suites:[]},{deferred:[]},{target:"windows"}]) assert.throws(()=>readVerifiedCoverage(dir,{...identity,...overrides},context));
  writeFileSync(join(dir,"report.lcov"),sealed+"tamper");
  assert.throws(()=>readVerifiedCoverage(dir,identity,context));
 }finally{rmSync(dir,{recursive:true,force:true});}
});

test("coverage cache saves reserve the combined eligible misses and native headroom", () => {
  const mib = 1024 ** 2;
  const receipt = { bytes: { registry: 400 * mib, target: 1000 * mib },
    caps: { registryBytes: 512 * mib, targetBytes: 1536 * mib }, eligible: { registry: true, target: true } };
  const restore = { registry: "miss", target: "miss" };
  const limit = STORAGE_CEILING_BYTES - NATIVE_HEADROOM_BYTES;
  const run = (usageBytes, overrides = {}) => admitCoverageCache({ receipt, restore,
    usage: { active_caches_size_in_bytes: usageBytes }, ...overrides });
  assert.deepEqual(run(limit - 1400 * mib).allowed, { registry: true, target: true });
  const over = run(limit - 1400 * mib + 1);
  assert.deepEqual(over.allowed, { registry: false, target: false });
  assert.equal(over.reason, "shared-cache-budget");
  assert.equal(run(10714127921).reason, "shared-cache-budget");
  assert.deepEqual(run(limit - 400 * mib, { restore: { registry: "miss", target: "hit" } }).allowed, { registry: true, target: false });
  assert.deepEqual(run(0, { restore: { registry: "unknown", target: "failure" } }).allowed, { registry: false, target: false });
  assert.deepEqual(run(0, { receipt: { ...receipt, eligible: { registry: false, target: true } } }).allowed, { registry: false, target: true });
  for (const value of [undefined, null, -1, 0.5, "0", Infinity, Number.MAX_SAFE_INTEGER + 1]) {
    const rejected = run(value);
    assert.equal(rejected.reason, "usage-unavailable");
    assert.deepEqual(rejected.allowed, { registry: false, target: false });
  }
});

test("real workflow receipt reaches the CLI and emits the two save decisions", () => {
  const dir = mkdtempSync(join(tmpdir(), "akra-sonar-cache-admission-"));
  try {
    const receiptPath = join(dir, "cache.json"), usagePath = join(dir, "usage.json"), output = join(dir, "outputs");
    const receipt = { schema: "akra.sonar-coverage-cache/1", sourceSha: "a".repeat(40), runId: "42", attempt: "1",
      caps: { registryBytes: 512 * 1024 ** 2, targetBytes: 1536 * 1024 ** 2 },
      bytes: { registry: 1000, target: 2000, kind: "regular-file-length" }, eligible: { registry: true, target: true } };
    const program = fileURLToPath(new URL("./sonar-cache-admission.mjs", import.meta.url));
    const run = (usage, overrides = {}) => {
      writeFileSync(receiptPath, JSON.stringify(receipt));
      writeFileSync(usagePath, usage); writeFileSync(output, "");
      execFileSync(process.execPath, [program, receiptPath, usagePath], { env: { ...process.env, GITHUB_OUTPUT: output,
        REGISTRY_RESTORE: "success", REGISTRY_HIT: "", TARGET_RESTORE: "success", TARGET_HIT: "false", ...overrides } });
      const decision = JSON.parse(readFileSync(receiptPath, "utf8"));
      assert.deepEqual(decision.caps, receipt.caps);
      return { output: readFileSync(output, "utf8"), decision: decision.saveAdmission };
    };
    const admitted = run(JSON.stringify({ active_caches_size_in_bytes: 0 }));
    assert.equal(admitted.output, "registry-allowed=true\ntarget-allowed=true\n");
    assert.equal(admitted.decision.proposedBytes, 3000);
    assert.equal(run(JSON.stringify({ active_caches_size_in_bytes: 0 }), { TARGET_HIT: "true" }).output, "registry-allowed=true\ntarget-allowed=false\n");
    assert.equal(run(JSON.stringify({ active_caches_size_in_bytes: 0 }), { TARGET_RESTORE: "failure" }).output, "registry-allowed=true\ntarget-allowed=false\n");
    assert.equal(run(JSON.stringify({ active_caches_size_in_bytes: STORAGE_CEILING_BYTES })).output, "registry-allowed=false\ntarget-allowed=false\n");
    assert.equal(run("unavailable").output, "registry-allowed=false\ntarget-allowed=false\n");
    assert.deepEqual(admitCoverageCache({ receipt: { ...receipt, caps: { registry: 1000, target: 2000 } },
      usage: { active_caches_size_in_bytes: 0 }, restore: { registry: "miss", target: "miss" } }).allowed, { registry: false, target: false });
  } finally { rmSync(dir, { recursive: true, force: true }); }
});

test("both saves require the new capacity admission while coverage sealing stays independent", () => {
  const text = readFileSync(new URL("../.github/workflows/sonar-coverage.yml", import.meta.url), "utf8").replaceAll("\r\n", "\n");
  assert.match(text, /id: coverage_cache_admission\n        if: success\(\) && inputs\.rust_cache\n        continue-on-error: true/);
  for (const kind of ["registry", "target"]) {
    assert.ok(text.includes("steps.coverage_cache_admission.outputs." + kind + "-allowed == 'true'"));
  }
  assert.ok(text.indexOf("Validate and seal Linux-scoped LCOV") < text.indexOf("Admit coverage cache saves"));
});

test("local preflight estimates paired misses from live capacity without writing evidence or workflow outputs", () => {
  const dir = mkdtempSync(join(tmpdir(), "akra-sonar-cache-preflight-"));
  try {
    const receiptPath = join(dir, "cache.json"), usagePath = join(dir, "usage.json"), output = join(dir, "outputs");
    const sourceSha = "a".repeat(40), runId = "42", attempt = "1";
    const receipt = { schema: "akra.sonar-coverage-cache/1", sourceSha, runId, attempt, contractDigest: "b".repeat(64),
      seal: "success", workspacePrune: "success", restore: { registry: "miss", target: "miss" },
      instrument: { exitCode: 0, commit: sourceSha, runId, attempt },
      caps: { registryBytes: 536870912, targetBytes: 1610612736 },
      eligible: { registry: true, target: true },
      bytes: { registry: 256972880, target: 940113086, kind: "regular-file-length" } };
    const program = fileURLToPath(new URL("./sonar-cache-admission.mjs", import.meta.url));
    writeFileSync(output, "unchanged");
    const run = (usage, sample = receipt) => {
      const original = JSON.stringify(sample);
      writeFileSync(receiptPath, original); writeFileSync(usagePath, usage);
      const result = spawnSync(process.execPath, [program, "--preflight", receiptPath, usagePath],
        { encoding: "utf8", env: { ...process.env, GITHUB_OUTPUT: output } });
      assert.equal(readFileSync(receiptPath, "utf8"), original);
      assert.equal(readFileSync(usagePath, "utf8"), usage);
      assert.equal(readFileSync(output, "utf8"), "unchanged");
      return { ...result, parsed: result.stdout ? JSON.parse(result.stdout) : null };
    };
    const usage = n => JSON.stringify({ active_caches_size_in_bytes: n });
    const limit = STORAGE_CEILING_BYTES - NATIVE_HEADROOM_BYTES - 1197085966;
    const fits = run(usage(limit));
    assert.equal(fits.status, 0);
    assert.equal(fits.parsed.status, "fits-snapshot");
    assert.equal(fits.parsed.maxUsageBytes, limit);
    assert.equal(fits.parsed.additionalFreeBytes, 0);
    assert.equal(fits.parsed.measured.sourceSha, sourceSha);
    const blocked = run(usage(limit + 1));
    assert.equal(blocked.status, 2);
    assert.equal(blocked.parsed.status, "blocked");
    assert.equal(blocked.parsed.additionalFreeBytes, 1);
    for (const badUsage of [usage("0"), "{}", "unavailable"]) {
      const unknown = run(badUsage);
      assert.equal(unknown.status, 2);
      assert.equal(unknown.parsed.status, "usage-unavailable");
      assert.equal(unknown.parsed.additionalFreeBytes, null);
    }
    for (const invalid of [
      { ...receipt, restore: { registry: "hit", target: "miss" } },
      { ...receipt, seal: "failure" },
      { ...receipt, instrument: { ...receipt.instrument, attempt: "2" } },
      { ...receipt, eligible: { registry: true, target: false } },
    ]) {
      const result = run(usage(0), invalid);
      assert.equal(result.status, 1);
      assert.match(result.stderr, /preflight requires/);
      assert.equal(result.parsed, null);
    }
  } finally { rmSync(dir, { recursive: true, force: true }); }
});
