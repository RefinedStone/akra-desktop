import test from "node:test";
import assert from "node:assert/strict";
import { normalizeLcov,readVerifiedCoverage } from "./sonar-coverage.mjs";
import { manifestFor,REPOSITORY } from "./sonar-report.mjs";
import { mkdtempSync,writeFileSync,rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
const root=process.cwd();
const tracked=new Set(["src/lib.rs","src/tests.rs","desktop/src/main/index.ts","desktop/src/shared/protocol/generated/foo.ts"]);
const context={root,tracked,lineCount:()=>10,kind:"rust-lcov"};
const rust="SF:src/lib.rs\nDA:1,1\nDA:2,0\nLF:2\nLH:1\nend_of_record\n";
test("normalizes absolute Rust and desktop-relative TS with distinct scope",()=>{
 assert.equal(normalizeLcov(rust.replace("src/lib.rs",join(root,"src/lib.rs")),context),rust);
 const ts="SF:src/main/index.ts\nDA:1,0\nLF:1\nLH:0\nend_of_record\n";
 assert.equal(normalizeLcov(ts,{...context,kind:"ts-lcov"}),ts.replace("SF:src/","SF:desktop/src/"));
});
test("excludes named test/generated files, not real hit/miss data",()=>{
 assert.equal(normalizeLcov(rust+rust.replace("src/lib.rs","src/tests.rs"),context),rust);
 assert.throws(()=>normalizeLcov(rust.replace("src/lib.rs","src/tests.rs"),context),/empty/);
});
test("accepts explicitly empty type-only records alongside measured lines, not all-empty reports",()=>{
 const empty="SF:src/tests.rs\nLF:0\nLH:0\nend_of_record\n";
 assert.equal(normalizeLcov(rust+empty,context),rust);
 assert.throws(()=>normalizeLcov(rust.replace("src/lib.rs","src/lib.rs").replace(/DA:.*\n/g,"").replace("LF:2","LF:0").replace("LH:1","LH:0"),context),/empty/);
 const ts="SF:src/main/index.ts\nLF:0\nLH:0\nend_of_record\n";
 assert.throws(()=>normalizeLcov(ts,{...context,kind:"ts-lcov"}),/empty/);
});
test("rejects missing, malformed, duplicated, escaping or invalid line counts",()=>{
 for(const invalid of ["",rust+rust,rust.replace("DA:2,0","DA:20,0"),rust.replace("DA:2,0","DA:1,0"),rust.replace("LF:2","LF:1"),rust.replace("LH:1","LH:2"),rust.replace("src/lib.rs","../src/lib.rs"),rust.replace("src/lib.rs","src/untracked.rs"),rust.replace("end_of_record",""),rust.replace("DA:1,1","DA:1,-1"),rust.replace("DA:1,1","BOGUS:1")]) assert.throws(()=>normalizeLcov(invalid,context),invalid);
});
test("requires exact scope/suites/platform/attempt/digest; partial or tampered rejected",()=>{
 const identity={kind:"rust-lcov",repository:REPOSITORY,sourceSha:"a".repeat(40),sourceTreeSha:"b".repeat(40),runId:"42",runAttempt:"1",workflow:".github/workflows/sonar-coverage.yml",lane:"rust",event:"workflow_dispatch",ref:"refs/heads/dev",scope:"linux-host",target:"x86_64-unknown-linux-gnu",flags:["--workspace"],toolchain:{rustc:"1.95.0"},coveredPackages:["akra"],suites:["workspace"],excluded:["fixtures"],deferred:["Windows/macOS-only"]};
 const dir=mkdtempSync(join(tmpdir(),"sonar-coverage-"));
 try{
  writeFileSync(join(dir,"report.lcov"),rust);
  writeFileSync(join(dir,"manifest.json"),JSON.stringify(manifestFor(rust,identity)));
  assert.equal(readVerifiedCoverage(dir,identity,context).toString(),rust);
  for(const overrides of [{runAttempt:"2"},{sourceSha:"c".repeat(40)},{scope:"partial"},{suites:[]},{deferred:[]},{target:"windows"}]) assert.throws(()=>readVerifiedCoverage(dir,{...identity,...overrides},context));
  writeFileSync(join(dir,"report.lcov"),rust+"tamper");
  assert.throws(()=>readVerifiedCoverage(dir,identity,context));
 }finally{rmSync(dir,{recursive:true,force:true});}
});
